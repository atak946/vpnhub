//! Windows servis kaydı (install/uninstall) ve SCM giriş noktası (run).

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceInfo,
    ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use crate::{pipe_server, tunnel, wrapper};

pub const SERVICE_NAME: &str = "VPNHubTunnel";
const DISPLAY_NAME: &str = "VPN Hub Tunnel";
const DESCRIPTION: &str = "VPN Hub: OpenConnect tünelini kurar ve yönetir.";
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_GRACE: Duration = Duration::from_secs(5);
const STOP_POLL: Duration = Duration::from_millis(300);

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn install() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(err)?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
        .map_err(|e| format!("Servis yöneticisine erişilemedi (yönetici gerekir): {e}"))?;
    // Varsa eskisini kaldır (güncelleme)
    let _ = uninstall_with(&manager);
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec![OsString::from("run")],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let service = manager
        .create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS)
        .map_err(|e| format!("Servis oluşturulamadı: {e}"))?;
    let _ = service.set_description(DESCRIPTION);
    service.start::<&str>(&[]).map_err(|e| format!("Servis başlatılamadı: {e}"))?;
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("Servis yöneticisine erişilemedi (yönetici gerekir): {e}"))?;
    uninstall_with(&manager)?;
    // Servis durunca tünel kapanmış olur; kalan NRPT kuralları/ortam temizlenir
    wrapper::cleanup_after_exit();
    Ok(())
}

fn uninstall_with(manager: &ServiceManager) -> Result<(), String> {
    let service = manager
        .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)
        .map_err(err)?;
    if service.query_status().map_err(err)?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        let deadline = std::time::Instant::now() + STOP_TIMEOUT;
        while std::time::Instant::now() < deadline {
            if service.query_status().map(|s| s.current_state == ServiceState::Stopped).unwrap_or(true) {
                break;
            }
            std::thread::sleep(STOP_POLL);
        }
    }
    service.delete().map_err(|e| format!("Servis silinemedi: {e}"))
}

define_windows_service!(ffi_service_main, service_main);

pub fn run_dispatcher() -> Result<(), String> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main).map_err(|e| format!("Servis başlatılamadı: {e}"))
}

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run_service() {
        eprintln!("vpnhub-service: {e}");
    }
}

fn status(state: ServiceState, accept: ServiceControlAccept) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: STOP_TIMEOUT,
        process_id: None,
    }
}

fn run_service() -> Result<(), String> {
    let stopping = Arc::new(AtomicBool::new(false));
    let flag = stopping.clone();
    let handle = service_control_handler::register(SERVICE_NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            flag.store(true, Ordering::SeqCst);
            pipe_server::wake();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })
    .map_err(err)?;
    handle
        .set_service_status(status(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN))
        .map_err(err)?;

    let shared = tunnel::new_shared();
    {
        let mut inner = shared.lock().unwrap();
        tunnel::push_log(&mut inner, "servis başladı");
    }
    // Önceki bir çalışmadan kalmış NRPT kuralları ve rota ortamı
    wrapper::cleanup_after_exit();

    let stop_flag = stopping.clone();
    let result = pipe_server::run(shared.clone(), move || stop_flag.load(Ordering::SeqCst));

    handle.set_service_status(status(ServiceState::StopPending, ServiceControlAccept::empty())).map_err(err)?;
    tunnel::stop(&shared, STOP_GRACE);
    handle.set_service_status(status(ServiceState::Stopped, ServiceControlAccept::empty())).map_err(err)?;
    result
}
