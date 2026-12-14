// Windows tun for the OpenVPN 3 core: packets go through wintun.dll (the same signed driver
// VPN Hub ships for openconnect); addresses, routes and DNS are applied by the VPN Hub service
// (vpnc-script-win.js), which receives the pushed settings through the establish callback.
//
// The core's own Windows tun (TunWin) needs OpenVPN's Wintun ring-buffer driver, so it is not
// used. Included by ovpnglue.cpp after TunSettings.
#pragma once

#include <windows.h>
#include <iphlpapi.h>
#include <netioapi.h>

#include <atomic>
#include <memory>
#include <thread>

#include <openvpn/tun/builder/capture.hpp>
#include <openvpn/tun/client/tunbase.hpp>
#include <openvpn/tun/client/tunprop.hpp>
#include <openvpn/tun/extern/config.hpp>

namespace wintun {

typedef struct _WINTUN_ADAPTER *Adapter;
typedef struct _TUN_SESSION *Session;

typedef Adapter(WINAPI *CreateAdapterFn)(LPCWSTR name, LPCWSTR tunnel_type, const GUID *guid);
typedef void(WINAPI *CloseAdapterFn)(Adapter adapter);
typedef void(WINAPI *GetAdapterLuidFn)(Adapter adapter, NET_LUID *luid);
typedef Session(WINAPI *StartSessionFn)(Adapter adapter, DWORD capacity);
typedef void(WINAPI *EndSessionFn)(Session session);
typedef HANDLE(WINAPI *GetReadWaitEventFn)(Session session);
typedef BYTE *(WINAPI *ReceivePacketFn)(Session session, DWORD *size);
typedef void(WINAPI *ReleaseReceivePacketFn)(Session session, const BYTE *packet);
typedef BYTE *(WINAPI *AllocateSendPacketFn)(Session session, DWORD size);
typedef void(WINAPI *SendPacketFn)(Session session, const BYTE *packet);

/// Interface name; the service and the app's traffic counters look for this alias
constexpr const wchar_t *ADAPTER_NAME = L"VPNHub";
constexpr const wchar_t *TUNNEL_TYPE = L"VPN Hub";
/// Ring capacity (power of two between 128 KiB and 64 MiB)
constexpr DWORD RING_CAPACITY = 0x400000;

struct Api
{
    HMODULE dll = nullptr;
    CreateAdapterFn create_adapter = nullptr;
    CloseAdapterFn close_adapter = nullptr;
    GetAdapterLuidFn get_luid = nullptr;
    StartSessionFn start_session = nullptr;
    EndSessionFn end_session = nullptr;
    GetReadWaitEventFn read_event = nullptr;
    ReceivePacketFn receive = nullptr;
    ReleaseReceivePacketFn release = nullptr;
    AllocateSendPacketFn allocate = nullptr;
    SendPacketFn send = nullptr;

    template <typename T>
    bool load_fn(T &fn, const char *name)
    {
        fn = reinterpret_cast<T>(reinterpret_cast<void *>(::GetProcAddress(dll, name)));
        return fn != nullptr;
    }

    /// wintun.dll next to the executable (Program Files, not writable by users)
    bool load()
    {
        if (dll)
            return true;
        dll = ::LoadLibraryExW(L"wintun.dll", nullptr, LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!dll)
            return false;
        return load_fn(create_adapter, "WintunCreateAdapter") && load_fn(close_adapter, "WintunCloseAdapter")
               && load_fn(get_luid, "WintunGetAdapterLUID") && load_fn(start_session, "WintunStartSession")
               && load_fn(end_session, "WintunEndSession") && load_fn(read_event, "WintunGetReadWaitEvent")
               && load_fn(receive, "WintunReceivePacket") && load_fn(release, "WintunReleaseReceivePacket")
               && load_fn(allocate, "WintunAllocateSendPacket") && load_fn(send, "WintunSendPacket");
    }
};

/// One adapter per process, kept across reconnects; removed when the process ends
struct Shared
{
    Api api;
    Adapter adapter = nullptr;
    DWORD if_index = 0;

    std::string open()
    {
        if (adapter)
            return {};
        if (!api.load())
            return "wintun.dll could not be loaded (" + std::to_string(::GetLastError()) + ")";
        adapter = api.create_adapter(ADAPTER_NAME, TUNNEL_TYPE, nullptr);
        if (!adapter)
            return "Wintun adapter could not be created (" + std::to_string(::GetLastError()) + ")";
        NET_LUID luid{};
        api.get_luid(adapter, &luid);
        NET_IFINDEX index = 0;
        if (::ConvertInterfaceLuidToIndex(&luid, &index) != NO_ERROR)
            return "Wintun adapter index could not be read";
        if_index = index;
        return {};
    }

    ~Shared()
    {
        if (adapter)
            api.close_adapter(adapter);
    }
};

inline Shared &shared()
{
    static Shared s;
    return s;
}

} // namespace wintun

namespace {

/// Pushed settings from the core's capture builder, in the format of the macOS callback
inline TunSettings settings_from_capture(const openvpn::TunBuilderCapture &cap)
{
    TunSettings t;
    t.remote = cap.remote_address.address;
    t.remote_ipv6 = cap.remote_address.ipv6;
    for (const auto &a : cap.tunnel_addresses)
        t.addresses.push_back({a.address, static_cast<int>(a.prefix_length), a.ipv6});
    t.reroute_ipv4 = cap.reroute_gw.ipv4;
    t.reroute_ipv6 = cap.reroute_gw.ipv6;
    for (const auto &r : cap.add_routes)
        t.routes.push_back({r.address, static_cast<int>(r.prefix_length), r.ipv6});
    for (const auto &r : cap.exclude_routes)
        t.excluded.push_back({r.address, static_cast<int>(r.prefix_length), r.ipv6});
    for (const auto &[priority, server] : cap.dns_options.servers)
    {
        for (const auto &addr : server.addresses)
            t.dns_servers.push_back(addr.address);
        for (const auto &domain : server.domains)
            t.split_domains.push_back(domain.to_string());
    }
    for (const auto &domain : cap.dns_options.search_domains)
        t.search_domains.push_back(domain.to_string());
    t.mtu = cap.mtu;
    return t;
}

/// Shared with the reader thread. RCPtr refcounts are not thread-safe, so the reader never
/// touches the client object: it posts to the io thread, which checks `alive` first.
struct Link
{
    std::atomic<bool> alive{true};
    openvpn::TunClientParent *parent = nullptr;
};

class WintunClient : public openvpn::TunClient
{
  public:
    using Ptr = openvpn::RCPtr<WintunClient>;

    ~WintunClient() override
    {
        stop();
    }

    WintunClient(openvpn_io::io_context &io,
                 openvpn::TunClientParent &parent,
                 const openvpn::ExternalTun::Config &conf,
                 ovg_establish_fn establish,
                 void *ctx)
        : io_(io), parent_(parent), conf_(conf), establish_(establish), ctx_(ctx)
    {
    }

    void tun_start(const openvpn::OptionList &opt, openvpn::TransportClient &transcli, openvpn::CryptoDCSettings &) override
    {
        using namespace openvpn;
        try
        {
            halt_ = false;
            TunBuilderCapture::Ptr cap(new TunBuilderCapture());
            TunProp::State::Ptr state(new TunProp::State());
            parent_.tun_pre_tun_config();
            TunProp::configure_builder(cap.get(), state.get(), conf_.stats.get(), transcli.server_endpoint_addr(),
                                       conf_.tun_prop, opt, nullptr, false);
            if (const auto *v4 = cap->vpn_ipv4())
                vpn_ip4_ = v4->address;
            if (const auto *v6 = cap->vpn_ipv6())
                vpn_ip6_ = v6->address;
            mtu_ = cap->mtu;

            auto &w = wintun::shared();
            const std::string err = w.open();
            if (!err.empty())
                return fail(err);

            TunSettings settings = settings_from_capture(*cap);
            if (settings.remote.empty())
                settings.remote = transcli.server_endpoint_addr().to_string();
            std::string json = settings.to_json();
            // {"tun_index":N, ...}: the service configures this interface
            json.insert(1, "\"tun_index\":" + std::to_string(w.if_index) + ",");
            parent_.tun_pre_route_config();
            if (!establish_ || establish_(ctx_, json.c_str()) < 0)
                return fail("the VPN Hub service could not apply the tunnel settings");

            session_ = w.api.start_session(w.adapter, wintun::RING_CAPACITY);
            if (!session_)
                return fail("Wintun session could not be started (" + std::to_string(::GetLastError()) + ")");
            quit_ = ::CreateEventW(nullptr, TRUE, FALSE, nullptr);
            link_ = std::make_shared<Link>();
            link_->parent = &parent_;
            reader_ = std::thread([this, link = link_] { read_loop(link); });
            parent_.tun_connected();
        }
        catch (const std::exception &e)
        {
            fail(e.what());
        }
    }

    void stop() override
    {
        halt_ = true;
        if (link_)
            link_->alive = false;
        if (quit_)
            ::SetEvent(quit_);
        if (reader_.joinable())
            reader_.join();
        if (session_)
        {
            wintun::shared().api.end_session(session_);
            session_ = nullptr;
        }
        if (quit_)
        {
            ::CloseHandle(quit_);
            quit_ = nullptr;
        }
    }

    void set_disconnect() override
    {
    }

    bool tun_send(openvpn::BufferAllocated &buf) override
    {
        if (halt_ || !session_ || buf.size() == 0)
            return false;
        auto &api = wintun::shared().api;
        BYTE *packet = api.allocate(session_, static_cast<DWORD>(buf.size()));
        if (!packet)
            return false; // ring full: drop
        std::memcpy(packet, buf.c_data(), buf.size());
        api.send(session_, packet);
        return true;
    }

    std::string tun_name() const override
    {
        return "VPNHub";
    }

    std::string vpn_ip4() const override
    {
        return vpn_ip4_;
    }

    std::string vpn_ip6() const override
    {
        return vpn_ip6_;
    }

    int vpn_mtu() const override
    {
        return mtu_;
    }

    std::uint32_t vpn_interface_index() const override
    {
        return wintun::shared().if_index;
    }

  private:
    void fail(const std::string &msg)
    {
        stop();
        parent_.tun_error(openvpn::Error::TUN_SETUP_FAILED, msg);
    }

    /// Wintun -> core. Runs on its own thread; packets are handed to the core's io thread.
    void read_loop(std::shared_ptr<Link> link)
    {
        auto &api = wintun::shared().api;
        HANDLE events[2] = {quit_, api.read_event(session_)};
        while (!halt_)
        {
            DWORD size = 0;
            BYTE *packet = api.receive(session_, &size);
            if (packet)
            {
                openvpn::BufferAllocated buf;
                conf_.frame->prepare(openvpn::Frame::READ_TUN, buf);
                if (size <= buf.remaining())
                {
                    buf.write(packet, size);
                    api.release(session_, packet);
                    openvpn_io::post(io_, [link, b = std::move(buf)]() mutable {
                        if (link->alive)
                            link->parent->tun_recv(b);
                    });
                }
                else
                {
                    api.release(session_, packet);
                }
                continue;
            }
            const DWORD err = ::GetLastError();
            if (err != ERROR_NO_MORE_ITEMS)
            {
                // ERROR_HANDLE_EOF: adapter going away
                if (!halt_)
                {
                    openvpn_io::post(io_, [link, err] {
                        if (link->alive)
                            link->parent->tun_error(openvpn::Error::TUN_READ_ERROR, "Wintun read failed (" + std::to_string(err) + ")");
                    });
                }
                return;
            }
            ::WaitForMultipleObjects(2, events, FALSE, INFINITE);
        }
    }

    openvpn_io::io_context &io_;
    openvpn::TunClientParent &parent_;
    openvpn::ExternalTun::Config conf_;
    ovg_establish_fn establish_;
    void *ctx_;
    wintun::Session session_ = nullptr;
    HANDLE quit_ = nullptr;
    std::thread reader_;
    std::shared_ptr<Link> link_;
    std::atomic<bool> halt_{false};
    std::string vpn_ip4_;
    std::string vpn_ip6_;
    int mtu_ = 0;
};

class WintunFactory : public openvpn::TunClientFactory
{
  public:
    WintunFactory(const openvpn::ExternalTun::Config &conf, ovg_establish_fn establish, void *ctx)
        : conf_(conf), establish_(establish), ctx_(ctx)
    {
    }

    openvpn::TunClient::Ptr new_tun_client_obj(openvpn_io::io_context &io,
                                               openvpn::TunClientParent &parent,
                                               openvpn::TransportClient *) override
    {
        return new WintunClient(io, parent, conf_, establish_, ctx_);
    }

    bool supports_epoch_data() override
    {
        return true;
    }

  private:
    openvpn::ExternalTun::Config conf_;
    ovg_establish_fn establish_;
    void *ctx_;
};

} // namespace
