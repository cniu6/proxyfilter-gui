//! The hooks themselves. A connection that cannot be handed to a running engine
//! is refused rather than sent out directly; only when no engine is running at
//! all does the program connect as usual.

use crate::protocol::{stays_local, Reply, Request, PIPE_NAME, REPLY_LEN};
use core::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use windows_sys::core::{BOOL, GUID};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ,
    HANDLE, HINSTANCE, INVALID_HANDLE_VALUE, TRUE,
};
use windows_sys::Win32::Networking::WinSock as ws;
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, IsWellKnownSid, TokenElevation, TokenUser,
    WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_WRITE_DATA, OPEN_EXISTING, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::System::Threading::{
    CreateThread, GetCurrentProcess, GetCurrentProcessId, OpenProcessToken,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

type ConnectFn = unsafe extern "system" fn(ws::SOCKET, *const ws::SOCKADDR, i32) -> i32;
type WsaConnectFn = unsafe extern "system" fn(
    ws::SOCKET,
    *const ws::SOCKADDR,
    i32,
    *const ws::WSABUF,
    *mut ws::WSABUF,
    *const ws::QOS,
    *const ws::QOS,
) -> i32;
type ConnectExFn = unsafe extern "system" fn(
    ws::SOCKET,
    *const ws::SOCKADDR,
    i32,
    *const c_void,
    u32,
    *mut u32,
    *mut OVERLAPPED,
) -> BOOL;

static CONNECT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WSA_CONNECT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CONNECT_EX: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// How long one connect waits for a busy engine before it is refused.
const PIPE_WAIT_MS: u32 = 2000;

/// Entry point the loader calls. The work happens on a new thread, outside
/// the loader lock.
#[no_mangle]
extern "system" fn DllMain(module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: `module` is our own handle; the thread runs `install`, which
        // lives as long as the module because `install` pins it first.
        unsafe {
            DisableThreadLibraryCalls(module);
            let thread = CreateThread(null(), 0, Some(install), null(), 0, null_mut());
            if !thread.is_null() {
                CloseHandle(thread);
            }
        }
    }
    TRUE
}

unsafe extern "system" fn install(_: *mut c_void) -> u32 {
    // Hooked code must never be unloaded under the program's feet.
    let mut pinned = null_mut();
    if GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
        install as *const () as *const u16,
        &mut pinned,
    ) == 0
    {
        return 1;
    }
    let mut data: ws::WSADATA = std::mem::zeroed();
    if ws::WSAStartup(0x0202, &mut data) != 0 {
        return 2;
    }
    let dll: Vec<u16> = "ws2_32.dll\0".encode_utf16().collect();
    let winsock = GetModuleHandleW(dll.as_ptr());
    if winsock.is_null() {
        return 3;
    }
    let connect = GetProcAddress(winsock, c"connect".as_ptr().cast());
    let wsa_connect = GetProcAddress(winsock, c"WSAConnect".as_ptr().cast());
    let targets = [
        (
            connect.map(|f| f as *mut c_void),
            hooked_connect as *const () as *mut c_void,
            &CONNECT,
        ),
        (
            wsa_connect.map(|f| f as *mut c_void),
            hooked_wsa_connect as *const () as *mut c_void,
            &WSA_CONNECT,
        ),
        (
            connect_ex(),
            hooked_connect_ex as *const () as *mut c_void,
            &CONNECT_EX,
        ),
    ];
    for (target, detour, original) in targets {
        let Some(target) = target else { continue };
        if let Ok(trampoline) = minhook::MinHook::create_hook(target, detour) {
            // Publish before enabling: the detour may run at once.
            original.store(trampoline, Ordering::Release);
            let _ = minhook::MinHook::enable_hook(target);
        }
    }
    0
}

/// `ConnectEx` has no export; Winsock hands out its address on a socket.
unsafe fn connect_ex() -> Option<*mut c_void> {
    let socket = ws::socket(ws::AF_INET as i32, ws::SOCK_STREAM, ws::IPPROTO_TCP);
    if socket == ws::INVALID_SOCKET {
        return None;
    }
    let guid: GUID = ws::WSAID_CONNECTEX;
    let mut function: *mut c_void = null_mut();
    let mut bytes = 0u32;
    let failed = ws::WSAIoctl(
        socket,
        ws::SIO_GET_EXTENSION_FUNCTION_POINTER,
        std::ptr::addr_of!(guid).cast(),
        std::mem::size_of::<GUID>() as u32,
        std::ptr::addr_of_mut!(function).cast(),
        std::mem::size_of::<*mut c_void>() as u32,
        &mut bytes,
        null_mut(),
        None,
    ) != 0;
    ws::closesocket(socket);
    (!failed && !function.is_null()).then_some(function)
}

/// A destination address in Winsock's layout.
enum Sockaddr {
    V4(ws::SOCKADDR_IN),
    V6(ws::SOCKADDR_IN6),
}

impl Sockaddr {
    fn new(addr: SocketAddr) -> Self {
        // SAFETY: both structures are plain integers, valid when zeroed.
        match addr {
            SocketAddr::V4(a) => unsafe {
                let mut out: ws::SOCKADDR_IN = std::mem::zeroed();
                out.sin_family = ws::AF_INET;
                out.sin_port = a.port().to_be();
                out.sin_addr.S_un.S_addr = u32::from_ne_bytes(a.ip().octets());
                Self::V4(out)
            },
            SocketAddr::V6(a) => unsafe {
                let mut out: ws::SOCKADDR_IN6 = std::mem::zeroed();
                out.sin6_family = ws::AF_INET6;
                out.sin6_port = a.port().to_be();
                out.sin6_addr.u.Byte = a.ip().octets();
                Self::V6(out)
            },
        }
    }

    fn as_ptr(&self) -> *const ws::SOCKADDR {
        match self {
            Self::V4(a) => (a as *const ws::SOCKADDR_IN).cast(),
            Self::V6(a) => (a as *const ws::SOCKADDR_IN6).cast(),
        }
    }

    fn len(&self) -> i32 {
        match self {
            Self::V4(_) => std::mem::size_of::<ws::SOCKADDR_IN>() as i32,
            Self::V6(_) => std::mem::size_of::<ws::SOCKADDR_IN6>() as i32,
        }
    }
}

unsafe fn read_sockaddr(name: *const ws::SOCKADDR, len: i32) -> Option<SocketAddr> {
    if name.is_null() || len < std::mem::size_of::<ws::SOCKADDR_IN>() as i32 {
        return None;
    }
    let family = std::ptr::read_unaligned(name.cast::<u16>());
    if family == ws::AF_INET {
        let a = std::ptr::read_unaligned(name.cast::<ws::SOCKADDR_IN>());
        let ip = Ipv4Addr::from(a.sin_addr.S_un.S_addr.to_ne_bytes());
        Some(SocketAddr::new(IpAddr::V4(ip), u16::from_be(a.sin_port)))
    } else if family == ws::AF_INET6 && len >= std::mem::size_of::<ws::SOCKADDR_IN6>() as i32 {
        let a = std::ptr::read_unaligned(name.cast::<ws::SOCKADDR_IN6>());
        let ip = Ipv6Addr::from(a.sin6_addr.u.Byte);
        Some(SocketAddr::new(IpAddr::V6(ip), u16::from_be(a.sin6_port)))
    } else {
        None
    }
}

enum Plan {
    Pass,
    Refuse(i32),
    Redirect(Sockaddr),
}

unsafe fn is_tcp(socket: ws::SOCKET) -> bool {
    let mut kind = 0i32;
    let mut len = std::mem::size_of::<i32>() as i32;
    ws::getsockopt(
        socket,
        ws::SOL_SOCKET,
        ws::SO_TYPE,
        std::ptr::addr_of_mut!(kind).cast(),
        &mut len,
    ) == 0
        && kind == ws::SOCK_STREAM
}

unsafe fn local_addr(socket: ws::SOCKET) -> Option<SocketAddr> {
    let mut storage: ws::SOCKADDR_STORAGE = std::mem::zeroed();
    let mut len = std::mem::size_of::<ws::SOCKADDR_STORAGE>() as i32;
    let name = std::ptr::addr_of_mut!(storage).cast::<ws::SOCKADDR>();
    (ws::getsockname(socket, name, &mut len) == 0)
        .then(|| read_sockaddr(name, len))
        .flatten()
}

/// The port the socket connects from, binding it first when the program has not.
unsafe fn source_port(socket: ws::SOCKET, wanted: SocketAddr) -> Result<u16, i32> {
    if let Some(local) = local_addr(socket).filter(|a| a.port() != 0) {
        // Bound to one adapter's address, the socket cannot reach loopback.
        let ip = local.ip().to_canonical();
        return if ip.is_unspecified() || ip.is_loopback() {
            Ok(local.port())
        } else {
            Err(ws::WSAENETUNREACH)
        };
    }
    let any = Sockaddr::new(if wanted.is_ipv4() {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
    } else {
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
    });
    if ws::bind(socket, any.as_ptr(), any.len()) != 0 {
        return Err(ws::WSAGetLastError());
    }
    local_addr(socket)
        .map(|a| a.port())
        .filter(|port| *port != 0)
        .ok_or(ws::WSAECONNREFUSED)
}

/// Whether the pipe belongs to this user, an administrator or the system.
/// While no engine runs, another account could create the name and steer the
/// connections of a program that is still hooked. An elevated program accepts
/// only the latter two, which the user's ordinary programs cannot claim.
unsafe fn trusted(pipe: HANDLE) -> bool {
    let mut owner: PSID = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    if GetSecurityInfo(
        pipe,
        SE_KERNEL_OBJECT,
        OWNER_SECURITY_INFORMATION,
        &mut owner,
        null_mut(),
        null_mut(),
        null_mut(),
        &mut descriptor,
    ) != 0
    {
        return false;
    }
    let trusted = IsWellKnownSid(owner, WinLocalSystemSid) != 0
        || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
        || is_own_unelevated_user(owner);
    LocalFree(descriptor);
    trusted
}

unsafe fn is_own_unelevated_user(sid: PSID) -> bool {
    let mut token = null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
        return false;
    }
    let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
    // TOKEN_USER is a pointer and a SID of at most 68 bytes.
    let mut buffer = [0u64; 32];
    let mut len = 0u32;
    let ok = GetTokenInformation(
        token,
        TokenElevation,
        std::ptr::addr_of_mut!(elevation).cast(),
        std::mem::size_of::<TOKEN_ELEVATION>() as u32,
        &mut len,
    ) != 0
        && elevation.TokenIsElevated == 0
        && GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut len,
        ) != 0;
    CloseHandle(token);
    ok && EqualSid(sid, (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) != 0
}

unsafe fn open_pipe() -> Result<Option<HANDLE>, ()> {
    let name: Vec<u16> = PIPE_NAME.encode_utf16().chain(Some(0)).collect();
    for _ in 0..2 {
        // Only the data rights: the generic write right would include making
        // more instances of the pipe, which clients are not granted.
        let pipe = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | FILE_WRITE_DATA,
            0,
            null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            null_mut(),
        );
        if pipe != INVALID_HANDLE_VALUE {
            return Ok(Some(pipe));
        }
        match GetLastError() {
            ERROR_FILE_NOT_FOUND => return Ok(None),
            ERROR_PIPE_BUSY if WaitNamedPipeW(name.as_ptr(), PIPE_WAIT_MS) != 0 => {}
            _ => break,
        }
    }
    Err(())
}

/// Ask the engine. `Ok(None)` means none is running.
unsafe fn ask(request: Request) -> Result<Option<Reply>, ()> {
    let Some(pipe) = open_pipe()? else {
        return Ok(None);
    };
    if !trusted(pipe) {
        CloseHandle(pipe);
        return Ok(None);
    }
    let reply = exchange(pipe, request);
    CloseHandle(pipe);
    reply.map(Some).ok_or(())
}

unsafe fn exchange(pipe: HANDLE, request: Request) -> Option<Reply> {
    let bytes = request.encode();
    let mut moved = 0u32;
    if WriteFile(
        pipe,
        bytes.as_ptr(),
        bytes.len() as u32,
        &mut moved,
        null_mut(),
    ) == 0
        || moved as usize != bytes.len()
    {
        return None;
    }
    let mut reply = [0u8; REPLY_LEN];
    let mut filled = 0;
    while filled < REPLY_LEN {
        let rest = reply.get_mut(filled..)?;
        if ReadFile(
            pipe,
            rest.as_mut_ptr(),
            rest.len() as u32,
            &mut moved,
            null_mut(),
        ) == 0
            || moved == 0
        {
            return None;
        }
        filled += moved as usize;
    }
    Reply::decode(&reply)
}

unsafe fn plan(socket: ws::SOCKET, name: *const ws::SOCKADDR, len: i32) -> Plan {
    let Some(wanted) = read_sockaddr(name, len) else {
        return Plan::Pass;
    };
    if wanted.port() == 0 || stays_local(wanted.ip()) || !is_tcp(socket) {
        return Plan::Pass;
    }
    let src_port = match source_port(socket, wanted) {
        Ok(port) => port,
        Err(code) => return Plan::Refuse(code),
    };
    let dst = SocketAddr::new(wanted.ip().to_canonical(), wanted.port());
    let request = Request {
        pid: GetCurrentProcessId(),
        src_port,
        dst,
    };
    match ask(request) {
        Ok(None) | Ok(Some(Reply::Pass)) => Plan::Pass,
        Ok(Some(Reply::Redirect(port))) => {
            // Keep the socket's own address family.
            let loopback = match (wanted.ip(), dst.ip()) {
                (IpAddr::V4(_), _) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                (IpAddr::V6(_), IpAddr::V4(_)) => IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped()),
                (IpAddr::V6(_), IpAddr::V6(_)) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            };
            Plan::Redirect(Sockaddr::new(SocketAddr::new(loopback, port)))
        }
        Err(()) => Plan::Refuse(ws::WSAECONNREFUSED),
    }
}

unsafe extern "system" fn hooked_connect(
    socket: ws::SOCKET,
    name: *const ws::SOCKADDR,
    len: i32,
) -> i32 {
    let original: ConnectFn = std::mem::transmute(CONNECT.load(Ordering::Acquire));
    match plan(socket, name, len) {
        Plan::Pass => original(socket, name, len),
        Plan::Redirect(to) => original(socket, to.as_ptr(), to.len()),
        Plan::Refuse(code) => {
            ws::WSASetLastError(code);
            ws::SOCKET_ERROR
        }
    }
}

unsafe extern "system" fn hooked_wsa_connect(
    socket: ws::SOCKET,
    name: *const ws::SOCKADDR,
    len: i32,
    caller: *const ws::WSABUF,
    callee: *mut ws::WSABUF,
    sqos: *const ws::QOS,
    gqos: *const ws::QOS,
) -> i32 {
    let original: WsaConnectFn = std::mem::transmute(WSA_CONNECT.load(Ordering::Acquire));
    match plan(socket, name, len) {
        Plan::Pass => original(socket, name, len, caller, callee, sqos, gqos),
        Plan::Redirect(to) => original(socket, to.as_ptr(), to.len(), caller, callee, sqos, gqos),
        Plan::Refuse(code) => {
            ws::WSASetLastError(code);
            ws::SOCKET_ERROR
        }
    }
}

unsafe extern "system" fn hooked_connect_ex(
    socket: ws::SOCKET,
    name: *const ws::SOCKADDR,
    len: i32,
    buffer: *const c_void,
    buffer_len: u32,
    sent: *mut u32,
    overlapped: *mut OVERLAPPED,
) -> BOOL {
    let original: ConnectExFn = std::mem::transmute(CONNECT_EX.load(Ordering::Acquire));
    match plan(socket, name, len) {
        Plan::Pass => original(socket, name, len, buffer, buffer_len, sent, overlapped),
        Plan::Redirect(to) => original(
            socket,
            to.as_ptr(),
            to.len(),
            buffer,
            buffer_len,
            sent,
            overlapped,
        ),
        Plan::Refuse(code) => {
            ws::WSASetLastError(code);
            0
        }
    }
}
