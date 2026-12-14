// vpnhub-ovpn.exe: OpenVPN 3 client run by the VPN Hub Windows service (LocalSystem).
//
// stdin (from the service), one item per line:
//   <key> <hex value>   config, username, password, response, dynamic_cookie, key_password
//   end                 parameters done; connect
//   ok | fail           answer to "configure"
//   stop                disconnect (stdin EOF also stops)
// stdout (to the service), one item per line:
//   log <text>
//   event <NAME> <info>
//   configure <json>    pushed settings + tun_index; the service applies them and answers
//   exit <code> <message>
//
// Secrets arrive only on stdin and are never written to stdout.

#include <windows.h>

#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <iostream>
#include <map>
#include <mutex>
#include <string>
#include <thread>

#include "ovpnglue.h"

namespace {

constexpr auto CONFIGURE_TIMEOUT = std::chrono::seconds(90);
const char *const PARAM_KEYS[] = {"config", "username", "password", "response", "dynamic_cookie", "key_password"};

std::mutex out_mutex;

void emit(const std::string &kind, const std::string &text)
{
    std::string line = kind;
    if (!text.empty())
    {
        line += ' ';
        for (const char c : text)
            line += (c == '\n' || c == '\r') ? ' ' : c;
    }
    std::lock_guard<std::mutex> lock(out_mutex);
    std::fwrite(line.data(), 1, line.size(), stdout);
    std::fputc('\n', stdout);
    std::fflush(stdout);
}

bool from_hex(const std::string &hex, std::string &out)
{
    if (hex.size() % 2 != 0)
        return false;
    out.clear();
    out.reserve(hex.size() / 2);
    auto nibble = [](char c) -> int {
        if (c >= '0' && c <= '9')
            return c - '0';
        if (c >= 'a' && c <= 'f')
            return c - 'a' + 10;
        if (c >= 'A' && c <= 'F')
            return c - 'A' + 10;
        return -1;
    };
    for (size_t i = 0; i < hex.size(); i += 2)
    {
        const int hi = nibble(hex[i]);
        const int lo = nibble(hex[i + 1]);
        if (hi < 0 || lo < 0)
            return false;
        out += static_cast<char>((hi << 4) | lo);
    }
    return true;
}

/// Commands from the service after the parameters
struct Control
{
    std::mutex mutex;
    std::condition_variable cv;
    enum class Answer
    {
        None,
        Ok,
        Fail
    } answer = Answer::None;
    bool stop = false;
    ovg_session *session = nullptr;
};

Control control;

void read_commands()
{
    std::string line;
    while (std::getline(std::cin, line))
    {
        if (!line.empty() && line.back() == '\r')
            line.pop_back();
        std::unique_lock<std::mutex> lock(control.mutex);
        if (line == "ok")
            control.answer = Control::Answer::Ok;
        else if (line == "fail")
            control.answer = Control::Answer::Fail;
        else if (line == "stop")
            break;
        control.cv.notify_all();
    }
    // "stop" or stdin closed (service gone)
    std::unique_lock<std::mutex> lock(control.mutex);
    control.stop = true;
    if (control.session)
        ovg_stop(control.session);
    control.cv.notify_all();
}

void on_log(void *, const char *line)
{
    emit("log", line ? line : "");
}

void on_event(void *, const char *name, const char *info, int, int)
{
    emit("event", std::string(name ? name : "") + " " + (info ? info : ""));
}

int on_establish(void *, const char *json)
{
    std::unique_lock<std::mutex> lock(control.mutex);
    control.answer = Control::Answer::None;
    lock.unlock();
    emit("configure", json ? json : "{}");
    lock.lock();
    const bool answered = control.cv.wait_for(lock, CONFIGURE_TIMEOUT, [] {
        return control.answer != Control::Answer::None || control.stop;
    });
    return answered && control.answer == Control::Answer::Ok ? 0 : -1;
}

} // namespace

int main()
{
    std::map<std::string, std::string> params;
    std::string line;
    bool complete = false;
    while (std::getline(std::cin, line))
    {
        if (!line.empty() && line.back() == '\r')
            line.pop_back();
        if (line == "end")
        {
            complete = true;
            break;
        }
        const auto space = line.find(' ');
        const std::string key = line.substr(0, space);
        std::string value;
        if (space == std::string::npos || !from_hex(line.substr(space + 1), value))
        {
            emit("exit", "2 invalid parameter line");
            return 2;
        }
        params[key] = value;
    }
    if (!complete || params["config"].empty())
    {
        emit("exit", "2 missing parameters");
        return 2;
    }

    auto get = [&](const char *key) -> const char * {
        const auto it = params.find(key);
        return it == params.end() || it->second.empty() ? nullptr : it->second.c_str();
    };
    ovg_params p{};
    p.config = get("config");
    p.username = get("username");
    p.password = get("password");
    p.response = get("response");
    p.dynamic_cookie = get("dynamic_cookie");
    p.key_password = get("key_password");
    p.log = on_log;
    p.establish = on_establish;
    p.event = on_event;

    char err[1024] = {};
    ovg_session *s = ovg_new(&p, err, sizeof(err));
    // Secrets are no longer needed here
    for (const char *key : PARAM_KEYS)
    {
        auto it = params.find(key);
        if (it != params.end())
            SecureZeroMemory(it->second.data(), it->second.size());
    }
    if (!s)
    {
        emit("exit", std::string("1 ") + err);
        return 1;
    }
    {
        std::lock_guard<std::mutex> lock(control.mutex);
        control.session = s;
    }
    std::thread(read_commands).detach();

    const int rc = ovg_run(s, err, sizeof(err));
    {
        std::lock_guard<std::mutex> lock(control.mutex);
        control.session = nullptr;
    }
    ovg_free(s);
    emit("exit", rc == 0 ? std::string("0") : std::string("1 ") + err);
    return rc == 0 ? 0 : 1;
}
