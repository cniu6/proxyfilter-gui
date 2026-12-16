/*
 * Definitions shared by proxyfilter_redirect.sys and ProxyFilter's user-mode
 * side (crates/proxyfilter-engine/src/redirect/wfp_redirect.rs). Keep both in
 * step: every size and offset here is checked by a Rust unit test.
 */
#pragma once

/* \\.\ProxyFilterRedirect; only SYSTEM and Administrators may open it. */
#define PFR_NT_DEVICE_NAME  L"\\Device\\ProxyFilterRedirect"
#define PFR_DOS_DEVICE_NAME L"\\DosDevices\\ProxyFilterRedirect"

#define PFR_PROTOCOL_VERSION 1u

/*
 * CTL_CODE(FILE_DEVICE_NETWORK, 0x800/0x801, METHOD_BUFFERED, FILE_WRITE_ACCESS)
 * START begins redirecting app TCP to the caller's loopback listeners. The
 * caller's process is the proxy: its own connections are never redirected.
 * Redirection stops on STOP or when the caller's handle is closed, so a
 * crashed ProxyFilter never leaves apps pointed at a dead port.
 */
#define PFR_IOCTL_START 0x0012A000u
#define PFR_IOCTL_STOP  0x0012A004u

/* Input of PFR_IOCTL_START (8 bytes). Ports in host byte order; 0 = family off. */
typedef struct _PFR_START {
    unsigned int Version;
    unsigned short Port4;
    unsigned short Port6;
} PFR_START;

/*
 * Redirect context attached to every redirected connection, read by the
 * proxy with WSAIoctl(SIO_QUERY_WFP_CONNECTION_REDIRECT_CONTEXT) on the
 * accepted socket (32 bytes, little-endian integers).
 */
#define PFR_CONTEXT_MAGIC 0x52465850u /* "PXFR" */

typedef struct _PFR_CONTEXT {
    unsigned int Magic;
    unsigned short Version;
    unsigned short Family;      /* 4 or 6 */
    unsigned int ProcessId;     /* the app that called connect() */
    unsigned short Port;        /* original remote port, host byte order */
    unsigned short Reserved;
    unsigned char Address[16];  /* original remote address, network byte order */
} PFR_CONTEXT;
