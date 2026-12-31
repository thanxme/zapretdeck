//! Windows Service Control Manager operations (advapi32) used instead of
//! spawning `sc.exe` / `net.exe`: query state, start, stop, create and delete
//! services, with waiting for the requested state.
use super::*;

type ScHandle = *mut core::ffi::c_void;

#[repr(C)]
struct ServiceStatus {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
}

#[repr(C)]
struct ServiceStatusProcess {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
    process_id: u32,
    service_flags: u32,
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> ScHandle;
    fn OpenServiceW(scm: ScHandle, name: *const u16, access: u32) -> ScHandle;
    fn CreateServiceW(
        scm: ScHandle,
        name: *const u16,
        display_name: *const u16,
        access: u32,
        service_type: u32,
        start_type: u32,
        error_control: u32,
        bin_path: *const u16,
        load_order_group: *const u16,
        tag_id: *mut u32,
        dependencies: *const u16,
        service_start_name: *const u16,
        password: *const u16,
    ) -> ScHandle;
    fn StartServiceW(service: ScHandle, num_args: u32, args: *const *const u16) -> i32;
    fn ControlService(service: ScHandle, control: u32, status: *mut ServiceStatus) -> i32;
    fn DeleteService(service: ScHandle) -> i32;
    fn CloseServiceHandle(handle: ScHandle) -> i32;
    fn QueryServiceStatusEx(
        service: ScHandle,
        info_level: i32,
        buffer: *mut u8,
        buf_size: u32,
        bytes_needed: *mut u32,
    ) -> i32;
}

const SC_MANAGER_CONNECT: u32 = 0x0001;
const SC_MANAGER_CREATE_SERVICE: u32 = 0x0002;
const SERVICE_QUERY_STATUS: u32 = 0x0004;
const SERVICE_START: u32 = 0x0010;
const SERVICE_STOP: u32 = 0x0020;
const SERVICE_DELETE: u32 = 0x0001_0000;
const SERVICE_KERNEL_DRIVER: u32 = 0x0000_0001;
const SERVICE_DEMAND_START: u32 = 0x0000_0003;
const SERVICE_ERROR_NORMAL: u32 = 0x0000_0001;
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;

const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
const ERROR_SERVICE_MARKED_FOR_DELETE: u32 = 1072;
const ERROR_SERVICE_EXISTS: u32 = 1073;
const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;

/// Current state of a service: `not_installed`, `stopped`, `start_pending`,
/// `stop_pending`, `running`, `continue_pending`, `pause_pending`, `paused`
/// or `unknown`.
pub(crate) fn service_state(name: &str) -> String {
    let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
    if scm.is_null() {
        return "unknown".into();
    }
    let wname = wide(name);
    let service = unsafe { OpenServiceW(scm, wname.as_ptr(), SERVICE_QUERY_STATUS) };
    if service.is_null() {
        let err = unsafe { GetLastError() };
        unsafe { CloseServiceHandle(scm) };
        return if err == ERROR_SERVICE_DOES_NOT_EXIST {
            "not_installed".into()
        } else {
            "unknown".into()
        };
    }
    let mut status: ServiceStatusProcess = unsafe { std::mem::zeroed() };
    let mut needed: u32 = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            service,
            0, // SC_STATUS_PROCESS_INFO
            &mut status as *mut ServiceStatusProcess as *mut u8,
            std::mem::size_of::<ServiceStatusProcess>() as u32,
            &mut needed,
        )
    };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(scm);
    }
    if ok == 0 {
        return "unknown".into();
    }
    match status.current_state {
        1 => "stopped",
        2 => "start_pending",
        3 => "stop_pending",
        4 => "running",
        5 => "continue_pending",
        6 => "pause_pending",
        7 => "paused",
        _ => "unknown",
    }
    .into()
}

/// Opens the SCM and the named service; returns the error code on failure.
fn open_service(name: &str, access: u32) -> Result<(ScHandle, ScHandle), u32> {
    let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
    if scm.is_null() {
        return Err(unsafe { GetLastError() });
    }
    let wname = wide(name);
    let service = unsafe { OpenServiceW(scm, wname.as_ptr(), access) };
    if service.is_null() {
        let err = unsafe { GetLastError() };
        unsafe { CloseServiceHandle(scm) };
        return Err(err);
    }
    Ok((scm, service))
}

/// Starts a service and waits up to ~10 seconds until it is running. Returns 0
/// on success (including "already running") or the Win32 error code.
pub(crate) fn scm_start(name: &str) -> u32 {
    let state = service_state(name);
    if state == "running" {
        return 0;
    }
    if state == "not_installed" {
        return ERROR_SERVICE_DOES_NOT_EXIST;
    }
    let mut rc = 0u32;
    match open_service(name, SERVICE_START | SERVICE_QUERY_STATUS) {
        Ok((scm, service)) => {
            let ok = unsafe { StartServiceW(service, 0, std::ptr::null()) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_SERVICE_ALREADY_RUNNING {
                    rc = err;
                }
            }
            unsafe {
                CloseServiceHandle(service);
                CloseServiceHandle(scm);
            }
        }
        Err(err) => rc = err,
    }
    if rc != 0 {
        return rc;
    }
    for _ in 0..50 {
        if service_state(name) == "running" {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if service_state(name) == "running" {
        0
    } else {
        ERROR_SERVICE_NOT_ACTIVE
    }
}

/// Stops a service and waits up to `wait_ms` until it is stopped. Returns 0
/// when the service is stopped (or was not installed / already stopped).
pub(crate) fn scm_stop(name: &str, wait_ms: u64) -> u32 {
    let state = service_state(name);
    if state == "not_installed" || state == "stopped" {
        return 0;
    }
    let mut rc = 0u32;
    match open_service(name, SERVICE_STOP | SERVICE_QUERY_STATUS) {
        Ok((scm, service)) => {
            let mut status: ServiceStatus = unsafe { std::mem::zeroed() };
            let ok = unsafe { ControlService(service, SERVICE_CONTROL_STOP, &mut status) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_SERVICE_NOT_ACTIVE {
                    rc = err;
                }
            }
            unsafe {
                CloseServiceHandle(service);
                CloseServiceHandle(scm);
            }
        }
        Err(ERROR_SERVICE_DOES_NOT_EXIST) => return 0,
        Err(err) => rc = err,
    }
    if rc != 0 && rc != ERROR_SERVICE_NOT_ACTIVE {
        // The stop request itself failed; report the error unless the service
        // stopped anyway in the meantime.
        if service_state(name) == "stopped" {
            return 0;
        }
        return rc;
    }
    let deadline = Instant::now() + Duration::from_millis(wait_ms.max(200));
    loop {
        if service_state(name) == "stopped" || service_state(name) == "not_installed" {
            return 0;
        }
        if Instant::now() >= deadline {
            return 1;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Marks a service for deletion. Returns 0 when deleted (or not installed /
/// already marked for deletion).
pub(crate) fn scm_delete(name: &str) -> u32 {
    match open_service(name, SERVICE_DELETE) {
        Ok((scm, service)) => {
            let ok = unsafe { DeleteService(service) };
            let err = if ok == 0 {
                unsafe { GetLastError() }
            } else {
                0
            };
            unsafe {
                CloseServiceHandle(service);
                CloseServiceHandle(scm);
            }
            match err {
                0 | ERROR_SERVICE_DOES_NOT_EXIST | ERROR_SERVICE_MARKED_FOR_DELETE => 0,
                0x0000_0002 => 0,
                e => e,
            }
        }
        Err(ERROR_SERVICE_DOES_NOT_EXIST) | Err(ERROR_FILE_NOT_FOUND) => 0,
        Err(e) => e,
    }
}

/// Stops (when needed) and deletes a service, waiting until the service name is
/// gone from the SCM. Returns 0 when the service is not installed anymore.
pub(crate) fn scm_stop_and_delete(name: &str, wait_ms: u64) -> u32 {
    let state = service_state(name);
    if state == "not_installed" {
        return 0;
    }
    if state != "stopped" {
        let _ = scm_stop(name, wait_ms);
    }
    let rc = scm_delete(name);
    let deadline = Instant::now() + Duration::from_millis(wait_ms.max(200));
    loop {
        if service_state(name) == "not_installed" {
            return 0;
        }
        if Instant::now() >= deadline {
            return if rc != 0 { rc } else { 1 };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Creates a kernel driver service (demand start). Returns 0 on success.
pub(crate) fn scm_create_kernel(name: &str, bin_path: &str) -> u32 {
    let scm = unsafe {
        OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        )
    };
    if scm.is_null() {
        return unsafe { GetLastError() };
    }
    let wname = wide(name);
    let wpath = wide(bin_path);
    let service = unsafe {
        CreateServiceW(
            scm,
            wname.as_ptr(),
            wname.as_ptr(),
            SERVICE_START | SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_DELETE,
            SERVICE_KERNEL_DRIVER,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_NORMAL,
            wpath.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    let rc = if service.is_null() {
        let err = unsafe { GetLastError() };
        if err == ERROR_SERVICE_EXISTS {
            ERROR_SUCCESS
        } else {
            err
        }
    } else {
        unsafe { CloseServiceHandle(service) };
        0
    };
    unsafe { CloseServiceHandle(scm) };
    rc
}
