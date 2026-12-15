// C API over the OpenVPN 3 core client for the macOS network extension (Swift cannot call C++).
// One session = one connection attempt; all callbacks run on the thread that calls ovg_run.
#ifndef OVPNGLUE_H
#define OVPNGLUE_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ovg_session ovg_session;

/// A log line from the core (secrets are never passed to the core's log).
typedef void (*ovg_log_fn)(void *ctx, const char *line);

/// The server pushed its settings: apply them (routes, DNS, addresses) and return a datagram
/// socket that carries raw IP packets (no address family header), or -1 on failure.
/// settings_json: {"remote","remote_ipv6","addresses":[{"address","prefix","ipv6"}],
///   "reroute_ipv4","reroute_ipv6","routes":[{"address","prefix","ipv6"}],"excluded_routes":[...],
///   "dns_servers":[...],"search_domains":[...],"mtu"}
typedef int (*ovg_establish_fn)(void *ctx, const char *settings_json);

/// Core events (CONNECTED, RECONNECTING, AUTH_FAILED, DYNAMIC_CHALLENGE, ...).
/// For DYNAMIC_CHALLENGE, info is the CRV1 cookie.
typedef void (*ovg_event_fn)(void *ctx, const char *name, const char *info, int error, int fatal);

typedef struct {
    /// Profile text (.ovpn); every referenced file must be inline
    const char *config;
    /// Optional (NULL or empty when not needed)
    const char *username;
    const char *password;
    /// Static or dynamic challenge response
    const char *response;
    /// CRV1 cookie from a previous DYNAMIC_CHALLENGE event
    const char *dynamic_cookie;
    const char *key_password;
    ovg_log_fn log;
    ovg_establish_fn establish;
    ovg_event_fn event;
    void *ctx;
} ovg_params;

/// Parses the profile and stores the credentials. NULL on error (message in err).
ovg_session *ovg_new(const ovg_params *params, char *err, int errlen);

/// Connects and runs until the session ends. 0: stopped by ovg_stop; -1: error (message in err).
int ovg_run(ovg_session *s, char *err, int errlen);

/// Safe from any thread: ends ovg_run.
void ovg_stop(ovg_session *s);

/// Safe from any thread: drops the transport and reconnects now (network change).
void ovg_reconnect(ovg_session *s);

/// Safe from any thread: closes the transport and waits without timing out (network gone).
void ovg_pause(ovg_session *s);
/// Safe from any thread: reconnects after ovg_pause.
void ovg_resume(ovg_session *s);

/// After ovg_run returned.
void ovg_free(ovg_session *s);

#ifdef __cplusplus
}
#endif

#endif
