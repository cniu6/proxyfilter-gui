//! The engine's end of the DLL's pipe: note where each hooked connection wanted
//! to go before it arrives at the relay.

use super::protocol::{Reply, Request, PIPE_NAME, REQUEST_LEN};
use super::table::{Ports, Table};
use anyhow::{Context, Result};
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;

/// How long a client has to send its request or take its reply.
const PATIENCE: Duration = Duration::from_secs(2);
/// Read and write data, without making further instances of the pipe.
const CLIENT_RIGHTS: u32 = 0x0012_019B;

/// The pipe's owner is what the DLL checks, so an elevated engine names the
/// administrators group. Interactive users may connect, since the engine may
/// run elevated or as a service while their programs do not.
fn sddl() -> Result<Vec<u16>> {
    let user = crate::ipc::current_user_sid()?;
    let owner = if crate::platform::is_process_elevated() {
        "O:BA"
    } else {
        ""
    };
    Ok(format!(
        "{owner}D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user})(A;;0x{CLIENT_RIGHTS:08X};;;IU)\0"
    )
    .encode_utf16()
    .collect())
}

fn instance(first: bool) -> Result<NamedPipeServer> {
    let sddl = sddl()?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl` is NUL terminated; `descriptor` is freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: `attributes` is valid for the duration of the call.
    let server = unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                PIPE_NAME,
                std::ptr::addr_of_mut!(attributes).cast(),
            )
    };
    // SAFETY: allocated by the conversion above and no longer used.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    server.context("无法创建进程注入的控制管道（是否已有另一个实例在运行？）")
}

/// Create the first instance now, so a taken name fails the start.
pub(super) fn bind() -> Result<NamedPipeServer> {
    instance(true)
}

pub(super) async fn serve(mut server: NamedPipeServer, table: Arc<Table>, ports: Ports) {
    loop {
        if server.connect().await.is_err() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let next = loop {
            match instance(false) {
                Ok(next) => break next,
                Err(err) => {
                    tracing::warn!(%err, "Cannot create another hook pipe instance");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        };
        let client = std::mem::replace(&mut server, next);
        tokio::spawn(answer(client, Arc::clone(&table), ports));
    }
}

fn client_pid(pipe: &NamedPipeServer) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: a connected server handle and a valid output pointer.
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }.ok()?;
    Some(pid)
}

async fn answer(mut pipe: NamedPipeServer, table: Arc<Table>, ports: Ports) {
    let mut bytes = [0u8; REQUEST_LEN];
    let read = tokio::time::timeout(PATIENCE, pipe.read_exact(&mut bytes)).await;
    if !matches!(read, Ok(Ok(_))) {
        return;
    }
    // The system knows who is calling; the message is not taken at its word.
    let Some(request) = Request::decode(&bytes).filter(|r| Some(r.pid) == client_pid(&pipe)) else {
        return;
    };
    // No listener for this family: hang up, and the program's connect fails.
    let Some(port) = ports.for_dst(request.dst) else {
        return;
    };
    table.announce(request);
    let reply = Reply::Redirect(port).encode();
    let sent = tokio::time::timeout(PATIENCE, pipe.write_all(&reply)).await;
    if matches!(sent, Ok(Ok(()))) {
        // Closing at once could discard the reply: wait for the client to.
        let mut rest = [0u8; 1];
        let _ = tokio::time::timeout(PATIENCE, pipe.read(&mut rest)).await;
    }
}
