#include "ocglue.h"

#include <openconnect.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

struct ocg_session {
    struct openconnect_info *vpn;
    /* FortiGate DTLS: newer FortiOS sends "GFtype heartbeat" control frames that
     * openconnect 9.21 rejects ("Unexpected pre-PPP packet header"), and data on the
     * DTLS channel is lost. Fortinet tunnels therefore stay on TLS. */
    int no_dtls;
    ocg_log_fn log;
    ocg_reconnected_fn reconnected;
    ocg_paused_fn paused;
    void *ctx;
    char *servercert;
    int cmd_fd;
    const struct oc_ip_info *ip;
};

/* Bu süre içinde yeniden bağlanılamazsa tünel kapanır ve uygulama baştan bağlanır */
#define RECONNECT_TIMEOUT_SECS 120
/* PacketTunnelProvider.retryDelay bundan kısa olmalı: yeniden deneme openconnect uyurken gelir */
#define RECONNECT_INTERVAL_SECS 5
#define DTLS_ATTEMPT_PERIOD_SECS 60
/* TLS soketinin ölü sayılma süreleri. openconnect nc/pulse'ta TLS kanalı için DPD yapmaz ve
 * connect() için zaman aşımı koymaz: ağ sessizce giderse tünel süresiz "bağlı" kalır. Soket
 * ölünce openconnect okuma hatası alır ve yeniden bağlanır.
 * Ağ değişiklikleri buraya kalmaz (NetworkMonitor); bu, Wi-Fi ayaktayken internetin kesilmesi
 * için (telefon paylaşımı, modem): macOS bunu bildirmez. Boştayken 5 + 5 * 1 sn, cevapsız veri
 * varken 10 sn. */
#define TCP_CONNECT_TIMEOUT_SECS 6
#define TCP_IDLE_SECS 5
#define TCP_PROBE_INTERVAL_SECS 1
#define TCP_PROBE_COUNT 5
#define TCP_UNACKED_TIMEOUT_SECS 10
#define LOG_LINE_MAX 1024

static void progress_cb(void *priv, int level, const char *fmt, ...) {
    struct ocg_session *s = priv;
    if (!s->log || level > PRG_INFO) return;
    char line[LOG_LINE_MAX];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    size_t n = strlen(line);
    while (n && (line[n - 1] == '\n' || line[n - 1] == '\r')) line[--n] = 0;
    s->log(s->ctx, level, line);
}

/// Sertifika CA ile doğrulanamadığında çağrılır: sadece bilinen parmak izi kabul
static int validate_cb(void *priv, const char *reason) {
    struct ocg_session *s = priv;
    (void)reason;
    return openconnect_check_peer_cert_hash(s->vpn, s->servercert) == 0 ? 0 : 1;
}

static void reconnected_cb(void *priv) {
    struct ocg_session *s = priv;
    if (s->reconnected) s->reconnected(s->ctx);
}

static void set_tcp_option(struct ocg_session *s, int fd, int opt, int value, const char *name) {
    if (setsockopt(fd, IPPROTO_TCP, opt, &value, sizeof value) == 0 || !s->log) return;
    char line[LOG_LINE_MAX];
    snprintf(line, sizeof line, "%s could not be set on the TLS socket", name);
    s->log(s->ctx, PRG_INFO, line);
}

/// openconnect her sunucu soketini (TLS ve DTLS/ESP) bağlamadan hemen önce çağırır
static void protect_socket_cb(void *priv, int fd) {
    struct ocg_session *s = priv;
    int type = 0;
    socklen_t len = sizeof type;
    if (getsockopt(fd, SOL_SOCKET, SO_TYPE, &type, &len) || type != SOCK_STREAM) return;
    int on = 1;
    (void)setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &on, sizeof on);
    set_tcp_option(s, fd, TCP_CONNECTIONTIMEOUT, TCP_CONNECT_TIMEOUT_SECS, "TCP_CONNECTIONTIMEOUT");
    set_tcp_option(s, fd, TCP_KEEPALIVE, TCP_IDLE_SECS, "TCP_KEEPALIVE");
    set_tcp_option(s, fd, TCP_KEEPINTVL, TCP_PROBE_INTERVAL_SECS, "TCP_KEEPINTVL");
    set_tcp_option(s, fd, TCP_KEEPCNT, TCP_PROBE_COUNT, "TCP_KEEPCNT");
    set_tcp_option(s, fd, TCP_RXT_CONNDROPTIME, TCP_UNACKED_TIMEOUT_SECS, "TCP_RXT_CONNDROPTIME");
}

/// Cookie verildiği için form beklenmez; gelirse reddet
static int auth_form_cb(void *priv, struct oc_auth_form *form) {
    (void)priv;
    (void)form;
    return OC_FORM_RESULT_ERR;
}

static void fail(char *err, int errlen, const char *msg) {
    if (err && errlen > 0) snprintf(err, (size_t)errlen, "%s", msg);
}

ocg_session *ocg_connect(const char *protocol, const char *url, const char *cookie,
                         const char *servercert, ocg_log_fn log, void *ctx,
                         char *err, int errlen) {
    if (!protocol || !url || !cookie || !servercert || !*servercert) {
        fail(err, errlen, "eksik bağlantı bilgisi");
        return NULL;
    }
    openconnect_init_ssl();
    struct ocg_session *s = calloc(1, sizeof *s);
    if (!s) return NULL;
    s->log = log;
    s->no_dtls = protocol && strcmp(protocol, "fortinet") == 0;
    s->ctx = ctx;
    s->cmd_fd = -1;
    s->servercert = strdup(servercert);
    s->vpn = openconnect_vpninfo_new("VPN Hub", validate_cb, NULL, auth_form_cb, progress_cb, s);
    if (!s->vpn || !s->servercert) {
        fail(err, errlen, "openconnect başlatılamadı");
        ocg_free(s);
        return NULL;
    }
    // Sistem CA deposuna güvenme: tek güven kaynağı parmak izi (validate_cb)
    openconnect_set_system_trust(s->vpn, 0);
    openconnect_set_reconnected_handler(s->vpn, reconnected_cb);
    openconnect_set_protect_socket_handler(s->vpn, protect_socket_cb);
    s->cmd_fd = openconnect_setup_cmd_pipe(s->vpn);
    if (openconnect_set_protocol(s->vpn, protocol) ||
        openconnect_parse_url(s->vpn, url) ||
        openconnect_set_cookie(s->vpn, cookie)) {
        fail(err, errlen, "geçersiz protokol, adres ya da cookie");
        ocg_free(s);
        return NULL;
    }
    // setup_dtls'i çağırmamak yetmez: pause sonrası PPP döngüsü DTLS'i kendisi yeniden dener
    if (s->no_dtls) openconnect_disable_dtls(s->vpn);
    if (openconnect_make_cstp_connection(s->vpn)) {
        fail(err, errlen, "sunucuya tünel bağlantısı kurulamadı");
        ocg_free(s);
        return NULL;
    }
    if (openconnect_get_ip_info(s->vpn, &s->ip, NULL, NULL) || !s->ip) {
        fail(err, errlen, "sunucu IP bilgisi göndermedi");
        ocg_free(s);
        return NULL;
    }
    return s;
}

const char *ocg_ip4_addr(ocg_session *s) { return s->ip ? s->ip->addr : NULL; }
const char *ocg_ip4_netmask(ocg_session *s) { return s->ip ? s->ip->netmask : NULL; }
int ocg_mtu(ocg_session *s) { return s->ip ? s->ip->mtu : 0; }
const char *ocg_domain(ocg_session *s) { return s->ip ? s->ip->domain : NULL; }
const char *ocg_gateway_addr(ocg_session *s) { return s->ip ? s->ip->gateway_addr : NULL; }

const char *ocg_dns(ocg_session *s, int i) {
    return (s->ip && i >= 0 && i < 3) ? s->ip->dns[i] : NULL;
}

static const char *nth(struct oc_split_include *l, int i) {
    for (; l && i > 0; i--) l = l->next;
    return l ? l->route : NULL;
}

const char *ocg_split_include(ocg_session *s, int i) { return s->ip ? nth(s->ip->split_includes, i) : NULL; }
const char *ocg_split_dns(ocg_session *s, int i) { return s->ip ? nth(s->ip->split_dns, i) : NULL; }

int ocg_attach_tun(ocg_session *s, int fd) {
    if (openconnect_setup_tun_fd(s->vpn, fd)) return -1;
    // ESP/DTLS kurulamazsa TLS üzerinden devam eder; hata sayılmaz
    if (!s->no_dtls) openconnect_setup_dtls(s->vpn, DTLS_ATTEMPT_PERIOD_SECS);
    return 0;
}

int ocg_run(ocg_session *s) {
    int rc;
    // Ana döngü sadece pause'da (ocg_reconnect) 0 döner; tekrar girmek bağlantıyı yeniden kurar
    while ((rc = openconnect_mainloop(s->vpn, RECONNECT_TIMEOUT_SECS, RECONNECT_INTERVAL_SECS)) == 0) {
        if (s->paused) s->paused(s->ctx);
    }
    return rc;
}

static void send_cmd(ocg_session *s, char cmd) {
    if (s && s->cmd_fd >= 0) (void)write(s->cmd_fd, &cmd, 1);
}

void ocg_cancel(ocg_session *s) { send_cmd(s, OC_CMD_CANCEL); }

void ocg_reconnect(ocg_session *s) { send_cmd(s, OC_CMD_PAUSE); }

void ocg_set_reconnected_handler(ocg_session *s, ocg_reconnected_fn fn) {
    if (s) s->reconnected = fn;
}

void ocg_set_paused_handler(ocg_session *s, ocg_paused_fn fn) {
    if (s) s->paused = fn;
}

void ocg_free(ocg_session *s) {
    if (!s) return;
    if (s->vpn) openconnect_vpninfo_free(s->vpn); // cmd pipe'ı da kapatır
    free(s->servercert);
    free(s);
}
