// OpenVPN 3 core client behind the C API in ovpnglue.h.
//
// The core is built in "tun builder" mode: it never touches the system's network settings
// itself. It hands the pushed settings to the host (the macOS network extension applies them
// through NEPacketTunnelNetworkSettings) and exchanges raw IP packets over the socket the
// host returns.

#ifdef _WIN32
// Windows: our own Wintun tun (wintun_tun.hpp) instead of the core's TunWin
#define OPENVPN_EXTERNAL_TUN_FACTORY
#elif !defined(USE_TUN_BUILDER)
#define USE_TUN_BUILDER
#endif
#define OPENVPN_CORE_API_VISIBILITY_HIDDEN

// Must come before other OpenVPN includes
#include <client/ovpncli.cpp>

#include <cstring>
#include <sstream>
#include <string>
#include <vector>

#include "ovpnglue.h"

namespace {

using namespace openvpn;

void copy_error(const std::string &msg, char *err, int errlen)
{
    if (err == nullptr || errlen <= 0)
        return;
    std::snprintf(err, static_cast<size_t>(errlen), "%s", msg.c_str());
}

std::string str_or_empty(const char *s)
{
    return s ? std::string(s) : std::string();
}

std::string json_escape(const std::string &s)
{
    std::string out;
    out.reserve(s.size() + 2);
    for (const unsigned char c : s)
    {
        switch (c)
        {
        case '"':
            out += "\\\"";
            break;
        case '\\':
            out += "\\\\";
            break;
        case '\n':
            out += "\\n";
            break;
        case '\r':
            out += "\\r";
            break;
        case '\t':
            out += "\\t";
            break;
        default:
            if (c < 0x20)
            {
                char buf[8];
                std::snprintf(buf, sizeof(buf), "\\u%04x", c);
                out += buf;
            }
            else
                out += static_cast<char>(c);
        }
    }
    return out;
}

struct Prefix
{
    std::string address;
    int prefix = 0;
    bool ipv6 = false;
};

/// Settings collected between tun_builder_new and tun_builder_establish
struct TunSettings
{
    std::string remote;
    bool remote_ipv6 = false;
    std::vector<Prefix> addresses;
    bool reroute_ipv4 = false;
    bool reroute_ipv6 = false;
    std::vector<Prefix> routes;
    std::vector<Prefix> excluded;
    std::vector<std::string> dns_servers;
    std::vector<std::string> search_domains;
    /// Only these names go to the VPN DNS (--dns server resolve-domains)
    std::vector<std::string> split_domains;
    int mtu = 0;

    static void prefixes(std::ostringstream &os, const char *key, const std::vector<Prefix> &list)
    {
        os << ",\"" << key << "\":[";
        for (size_t i = 0; i < list.size(); ++i)
        {
            os << (i ? "," : "") << "{\"address\":\"" << json_escape(list[i].address)
               << "\",\"prefix\":" << list[i].prefix << ",\"ipv6\":" << (list[i].ipv6 ? "true" : "false") << "}";
        }
        os << "]";
    }

    static void strings(std::ostringstream &os, const char *key, const std::vector<std::string> &list)
    {
        os << ",\"" << key << "\":[";
        for (size_t i = 0; i < list.size(); ++i)
            os << (i ? "," : "") << "\"" << json_escape(list[i]) << "\"";
        os << "]";
    }

    std::string to_json() const
    {
        std::ostringstream os;
        os << "{\"remote\":\"" << json_escape(remote) << "\",\"remote_ipv6\":" << (remote_ipv6 ? "true" : "false")
           << ",\"reroute_ipv4\":" << (reroute_ipv4 ? "true" : "false")
           << ",\"reroute_ipv6\":" << (reroute_ipv6 ? "true" : "false") << ",\"mtu\":" << mtu;
        prefixes(os, "addresses", addresses);
        prefixes(os, "routes", routes);
        prefixes(os, "excluded_routes", excluded);
        strings(os, "dns_servers", dns_servers);
        strings(os, "search_domains", search_domains);
        strings(os, "split_domains", split_domains);
        os << "}";
        return os.str();
    }
};

} // namespace

#ifdef _WIN32
#include "wintun_tun.hpp"
#endif

namespace {

class Client : public ClientAPI::OpenVPNClient
{
  public:
    explicit Client(const ovg_params &p)
        : log_fn_(p.log), establish_fn_(p.establish), event_fn_(p.event), ctx_(p.ctx)
    {
    }

    // --- tun builder: collect, then hand everything to the host at establish ---

    bool tun_builder_new() override
    {
        tun_ = TunSettings{};
        return true;
    }

    bool tun_builder_set_remote_address(const std::string &address, bool ipv6) override
    {
        tun_.remote = address;
        tun_.remote_ipv6 = ipv6;
        return true;
    }

    bool tun_builder_add_address(const std::string &address, int prefix_length, const std::string &, bool ipv6, bool) override
    {
        tun_.addresses.push_back({address, prefix_length, ipv6});
        return true;
    }

    bool tun_builder_reroute_gw(bool ipv4, bool ipv6, unsigned int) override
    {
        tun_.reroute_ipv4 = tun_.reroute_ipv4 || ipv4;
        tun_.reroute_ipv6 = tun_.reroute_ipv6 || ipv6;
        return true;
    }

    bool tun_builder_add_route(const std::string &address, int prefix_length, int, bool ipv6) override
    {
        tun_.routes.push_back({address, prefix_length, ipv6});
        return true;
    }

    bool tun_builder_exclude_route(const std::string &address, int prefix_length, int, bool ipv6) override
    {
        tun_.excluded.push_back({address, prefix_length, ipv6});
        return true;
    }

    bool tun_builder_set_dns_options(const DnsOptions &dns) override
    {
        for (const auto &[priority, server] : dns.servers)
        {
            for (const auto &addr : server.addresses)
                tun_.dns_servers.push_back(addr.address);
            for (const auto &domain : server.domains)
                tun_.split_domains.push_back(domain.to_string());
        }
        for (const auto &domain : dns.search_domains)
            tun_.search_domains.push_back(domain.to_string());
        return true;
    }

    bool tun_builder_set_mtu(int mtu) override
    {
        tun_.mtu = mtu;
        return true;
    }

    bool tun_builder_set_layer(int layer) override
    {
        // Layer 3 (tun) only; the core rejects tap profiles itself
        return layer == 3;
    }

    bool tun_builder_set_session_name(const std::string &) override
    {
        return true;
    }

    bool tun_builder_set_allow_family(int, bool) override
    {
        return true;
    }

    bool tun_builder_set_allow_local_dns(bool) override
    {
        return true;
    }

    bool tun_builder_add_proxy_bypass(const std::string &) override
    {
        return true;
    }

    bool tun_builder_set_proxy_auto_config_url(const std::string &) override
    {
        return true;
    }

    bool tun_builder_set_proxy_http(const std::string &, int) override
    {
        return true;
    }

    bool tun_builder_set_proxy_https(const std::string &, int) override
    {
        return true;
    }

    bool tun_builder_add_wins_server(const std::string &) override
    {
        return true;
    }

    int tun_builder_establish() override
    {
        if (!establish_fn_)
            return -1;
        return establish_fn_(ctx_, tun_.to_json().c_str());
    }

    bool tun_builder_persist() override
    {
        return true;
    }

    void tun_builder_establish_lite() override
    {
    }

    void tun_builder_teardown(bool) override
    {
    }

#ifdef _WIN32
    TunClientFactory *new_tun_factory(const ExternalTun::Config &conf, const OptionList &) override
    {
        return new WintunFactory(conf, establish_fn_, ctx_);
    }
#endif

    // --- client callbacks ---

    bool pause_on_connection_timeout() override
    {
        return false;
    }

    void event(const ClientAPI::Event &ev) override
    {
        if (event_fn_)
            event_fn_(ctx_, ev.name.c_str(), ev.info.c_str(), ev.error ? 1 : 0, ev.fatal ? 1 : 0);
    }

    void acc_event(const ClientAPI::AppCustomControlMessageEvent &) override
    {
    }

    void log(const ClientAPI::LogInfo &info) override
    {
        if (!log_fn_)
            return;
        // The core may pass several lines at once
        std::istringstream lines(info.text);
        std::string line;
        while (std::getline(lines, line))
        {
            if (!line.empty())
                log_fn_(ctx_, line.c_str());
        }
    }

    void external_pki_cert_request(ClientAPI::ExternalPKICertRequest &req) override
    {
        req.error = true;
        req.errorText = "External PKI is not supported";
    }

    void external_pki_sign_request(ClientAPI::ExternalPKISignRequest &req) override
    {
        req.error = true;
        req.errorText = "External PKI is not supported";
    }

  private:
    ovg_log_fn log_fn_;
    ovg_establish_fn establish_fn_;
    ovg_event_fn event_fn_;
    void *ctx_;
    TunSettings tun_;
};

} // namespace

struct ovg_session
{
    std::unique_ptr<Client> client;
};

extern "C" ovg_session *ovg_new(const ovg_params *p, char *err, int errlen)
{
    if (p == nullptr || p->config == nullptr)
    {
        copy_error("missing profile", err, errlen);
        return nullptr;
    }
    try
    {
        auto s = std::make_unique<ovg_session>();
        s->client = std::make_unique<Client>(*p);

        ClientAPI::Config config;
        config.content = p->config;
        config.guiVersion = "VPN Hub";
        // Keep the tunnel interface across reconnects when the pushed settings do not change
        config.tunPersist = true;
        config.connTimeout = 30;
        config.privateKeyPassword = str_or_empty(p->key_password);
        // The extension decides about DNS; never fall back to a public resolver
        config.googleDnsFallback = false;
        config.allowLocalLanAccess = true;
        // dhcp-option DOMAIN is a search domain (as in OpenVPN 2), not a split DNS list
        config.dhcpSearchDomainsAsSplitDomains = false;
        config.dco = false;

        ClientAPI::EvalConfig eval = s->client->eval_config(config);
        if (!eval.error && eval.externalPki && !eval.autologin)
        {
            // No cert/key but username/password: the server does not ask for a client
            // certificate (verify-client-cert none)
            config.disableClientCert = true;
            eval = s->client->eval_config(config);
        }
        if (eval.error)
        {
            copy_error("invalid profile: " + eval.message, err, errlen);
            return nullptr;
        }
        if (eval.externalPki && !config.disableClientCert)
        {
            copy_error("profile has no client certificate/key (external PKI is not supported)", err, errlen);
            return nullptr;
        }

        ClientAPI::ProvideCreds creds;
        creds.username = str_or_empty(p->username);
        creds.password = str_or_empty(p->password);
        creds.response = str_or_empty(p->response);
        creds.dynamicChallengeCookie = str_or_empty(p->dynamic_cookie);
        if (!eval.autologin || !creds.username.empty())
        {
            const ClientAPI::Status st = s->client->provide_creds(creds);
            if (st.error)
            {
                copy_error("credentials rejected: " + st.message, err, errlen);
                return nullptr;
            }
        }
        return s.release();
    }
    catch (const std::exception &e)
    {
        copy_error(e.what(), err, errlen);
        return nullptr;
    }
}

extern "C" int ovg_run(ovg_session *s, char *err, int errlen)
{
    if (s == nullptr)
        return -1;
    try
    {
        const ClientAPI::Status st = s->client->connect();
        if (st.error)
        {
            std::string msg = st.message;
            if (!st.status.empty())
                msg = st.status + (msg.empty() ? "" : ": " + msg);
            copy_error(msg, err, errlen);
            return -1;
        }
        return 0;
    }
    catch (const std::exception &e)
    {
        copy_error(e.what(), err, errlen);
        return -1;
    }
}

extern "C" void ovg_stop(ovg_session *s)
{
    if (s != nullptr)
        s->client->stop();
}

extern "C" void ovg_reconnect(ovg_session *s)
{
    if (s != nullptr)
        s->client->reconnect(0);
}

extern "C" void ovg_pause(ovg_session *s)
{
    if (s != nullptr)
        s->client->pause("network unavailable");
}

extern "C" void ovg_resume(ovg_session *s)
{
    if (s != nullptr)
        s->client->resume();
}

extern "C" void ovg_free(ovg_session *s)
{
    delete s;
}
