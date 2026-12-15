// openconnect'i ağ uzantısı içinde süren ince C katmanı.
// Swift değişken argümanlı C callback'i (progress) tanımlayamadığı için openconnect
// ile tüm konuşma burada; Swift sadece macOS ağ ayarlarını ve paket köprüsünü yapar.
#ifndef OCGLUE_H
#define OCGLUE_H

#include <stdint.h>

typedef struct ocg_session ocg_session;

/// Log satırı (level: 0 hata, 1 bilgi, 2 debug)
typedef void (*ocg_log_fn)(void *ctx, int level, const char *line);

/// openconnect kopan bağlantıyı yeniden kurduğunda çağrılır
typedef void (*ocg_reconnected_fn)(void *ctx);

/// ocg_reconnect isteği işlendi: eski bağlantı kapandı, yenisi kurulacak
typedef void (*ocg_paused_fn)(void *ctx);

/// Bağlanır (CSTP). Başarıda oturum, hatada NULL döner ve err'e mesaj yazar.
/// servercert zorunlu: sunucu sadece kimlik doğrulamada görülen parmak iziyle kabul edilir.
ocg_session *ocg_connect(const char *protocol, const char *url, const char *cookie,
                         const char *servercert, ocg_log_fn log, void *ctx,
                         char *err, int errlen);

/// Sunucunun verdiği IP bilgileri (oturum yaşadıkça geçerli)
const char *ocg_ip4_addr(ocg_session *s);
const char *ocg_ip4_netmask(ocg_session *s);
int ocg_mtu(ocg_session *s);
/// i. DNS sunucusu (yoksa NULL)
const char *ocg_dns(ocg_session *s, int i);
const char *ocg_domain(ocg_session *s);
/// Bağlanılan sunucunun IP adresi (macOS tunnelRemoteAddress için IP şart)
const char *ocg_gateway_addr(ocg_session *s);
/// i. split include rotası ("10.0.0.0/255.0.0.0"), yoksa NULL
const char *ocg_split_include(ocg_session *s, int i);
/// i. split DNS alanı, yoksa NULL
const char *ocg_split_dns(ocg_session *s, int i);

/// Tünel fd'sini bağlar (macOS: her paket 4 bayt htonl(AF_*) başlıklı) ve DTLS/ESP dener.
int ocg_attach_tun(ocg_session *s, int fd);
/// Kopana ya da iptal edilene kadar çalışır. Dönüş: openconnect_mainloop sonucu.
int ocg_run(ocg_session *s);
/// Başka bir thread'den güvenle çağrılır: ana döngüyü bitirir.
void ocg_cancel(ocg_session *s);
/// Başka bir thread'den güvenle çağrılır: bağlantıyı kapatıp hemen yeniden kurar
/// (ağ değiştiğinde eski soket ölü kalır; DPD'yi beklemeden yeni yoldan bağlanır).
void ocg_reconnect(ocg_session *s);
/// ocg_run'dan önce çağrılmalı
void ocg_set_reconnected_handler(ocg_session *s, ocg_reconnected_fn fn);
/// ocg_run'dan önce çağrılmalı
void ocg_set_paused_handler(ocg_session *s, ocg_paused_fn fn);
void ocg_free(ocg_session *s);

#endif
