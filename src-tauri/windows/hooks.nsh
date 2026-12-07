; VPN Hub — NSIS kurulum kancaları (Tauri bundle.windows.nsis.installerHooks)
; Tünel, LocalSystem olarak çalışan "VPNHubTunnel" Windows hizmetinde (vpnhub-service.exe) çalışır.
; Kurulum yönetici yetkisiyle (perMachine) yapıldığı için hizmet burada kurulup kaldırılır.
; nsExec: konsol penceresi açmadan çalıştırır, çıktıyı kurulum günlüğüne yazar.

!define VPNHUB_SERVICE_NAME "VPNHubTunnel"
!define VPNHUB_SERVICE_EXE "vpnhub-service.exe"

!macro NSIS_HOOK_PREINSTALL
  ; Güncelleme: çalışan hizmet exe'yi kilitler, dosyalar kopyalanmadan önce durdur
  DetailPrint "VPN Hub hizmeti durduruluyor (varsa)..."
  nsExec::ExecToLog '"$SYSDIR\sc.exe" stop ${VPNHUB_SERVICE_NAME}'
  Pop $0
  Sleep 2000
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "VPN Hub hizmeti kuruluyor..."
  nsExec::ExecToLog '"$INSTDIR\${VPNHUB_SERVICE_EXE}" install'
  Pop $0
  ${If} $0 != 0
    DetailPrint "VPN Hub hizmeti kurulamadı (çıkış kodu $0)."
    IfSilent +2
      MessageBox MB_ICONEXCLAMATION|MB_OK "VPN Hub hizmeti kurulamadı (çıkış kodu $0). Kurulumu yönetici olarak yeniden çalıştırın."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "VPN Hub hizmeti kaldırılıyor..."
  nsExec::ExecToLog '"$INSTDIR\${VPNHUB_SERVICE_EXE}" uninstall'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
!macroend
