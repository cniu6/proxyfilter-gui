/*
 * proxyfilter_redirect.sys: device object, IOCTLs and lifetime.
 * The WFP part is in callout.c.
 */
#include <ntddk.h>
#include <wdmsec.h>
#include "callout.h"
#include "shared.h"

DRIVER_INITIALIZE DriverEntry;
DRIVER_UNLOAD PfrUnload;
_Dispatch_type_(IRP_MJ_CREATE) _Dispatch_type_(IRP_MJ_CLOSE) DRIVER_DISPATCH PfrCreateClose;
_Dispatch_type_(IRP_MJ_CLEANUP) DRIVER_DISPATCH PfrCleanup;
_Dispatch_type_(IRP_MJ_DEVICE_CONTROL) DRIVER_DISPATCH PfrDeviceControl;

/* {6C7E3A51-2B0E-4F7B-9D52-6E1B4C2A9F10} */
static const GUID PFR_DEVICE_CLASS =
    {0x6c7e3a51, 0x2b0e, 0x4f7b, {0x9d, 0x52, 0x6e, 0x1b, 0x4c, 0x2a, 0x9f, 0x10}};

static PDEVICE_OBJECT g_Device;
static ERESOURCE g_Lock;
static BOOLEAN g_LockReady;
/* The handle that started redirection; its cleanup stops it. */
static PFILE_OBJECT g_Owner;

static VOID Lock(VOID)
{
    KeEnterCriticalRegion();
    ExAcquireResourceExclusiveLite(&g_Lock, TRUE);
}

static VOID Unlock(VOID)
{
    ExReleaseResourceLite(&g_Lock);
    KeLeaveCriticalRegion();
}

static NTSTATUS Complete(_In_ PIRP Irp, _In_ NTSTATUS Status, _In_ ULONG_PTR Info)
{
    Irp->IoStatus.Status = Status;
    Irp->IoStatus.Information = Info;
    IoCompleteRequest(Irp, IO_NO_INCREMENT);
    return Status;
}

NTSTATUS PfrCreateClose(_In_ PDEVICE_OBJECT Device, _Inout_ PIRP Irp)
{
    UNREFERENCED_PARAMETER(Device);
    return Complete(Irp, STATUS_SUCCESS, 0);
}

NTSTATUS PfrCleanup(_In_ PDEVICE_OBJECT Device, _Inout_ PIRP Irp)
{
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    UNREFERENCED_PARAMETER(Device);
    Lock();
    if (g_Owner == stack->FileObject) {
        PfrCalloutStop();
        g_Owner = NULL;
    }
    Unlock();
    return Complete(Irp, STATUS_SUCCESS, 0);
}

NTSTATUS PfrDeviceControl(_In_ PDEVICE_OBJECT Device, _Inout_ PIRP Irp)
{
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    ULONG code = stack->Parameters.DeviceIoControl.IoControlCode;
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    UNREFERENCED_PARAMETER(Device);

    Lock();
    if (code == PFR_IOCTL_START) {
        const PFR_START *start = (const PFR_START *)Irp->AssociatedIrp.SystemBuffer;
        if (stack->Parameters.DeviceIoControl.InputBufferLength < sizeof(PFR_START) || start == NULL) {
            status = STATUS_BUFFER_TOO_SMALL;
        } else if (start->Version != PFR_PROTOCOL_VERSION || start->Port4 == 0) {
            status = STATUS_INVALID_PARAMETER;
        } else if (g_Owner != NULL) {
            status = STATUS_DEVICE_BUSY;
        } else {
            /* The caller is the proxy; trust no PID it might claim. */
            UINT32 pid = (UINT32)(ULONG_PTR)PsGetCurrentProcessId();
            status = PfrCalloutStart(pid, start->Port4, start->Port6);
            if (NT_SUCCESS(status)) {
                g_Owner = stack->FileObject;
            }
        }
    } else if (code == PFR_IOCTL_STOP) {
        if (g_Owner == stack->FileObject) {
            PfrCalloutStop();
            g_Owner = NULL;
        }
        status = STATUS_SUCCESS;
    }
    Unlock();
    return Complete(Irp, status, 0);
}

VOID PfrUnload(_In_ PDRIVER_OBJECT Driver)
{
    UNICODE_STRING link = RTL_CONSTANT_STRING(PFR_DOS_DEVICE_NAME);
    UNREFERENCED_PARAMETER(Driver);
    PfrCalloutUninit();
    IoDeleteSymbolicLink(&link);
    if (g_Device != NULL) {
        IoDeleteDevice(g_Device);
        g_Device = NULL;
    }
    if (g_LockReady) {
        ExDeleteResourceLite(&g_Lock);
        g_LockReady = FALSE;
    }
}

NTSTATUS DriverEntry(_In_ PDRIVER_OBJECT Driver, _In_ PUNICODE_STRING RegistryPath)
{
    UNICODE_STRING name = RTL_CONSTANT_STRING(PFR_NT_DEVICE_NAME);
    UNICODE_STRING link = RTL_CONSTANT_STRING(PFR_DOS_DEVICE_NAME);
    /* SYSTEM and built-in Administrators only. */
    UNICODE_STRING sddl = RTL_CONSTANT_STRING(L"D:P(A;;GA;;;SY)(A;;GA;;;BA)");
    NTSTATUS status;
    UNREFERENCED_PARAMETER(RegistryPath);

    ExInitializeDriverRuntime(DrvRtPoolNxOptIn);
    status = ExInitializeResourceLite(&g_Lock);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    g_LockReady = TRUE;
    status = IoCreateDeviceSecure(Driver, 0, &name, FILE_DEVICE_NETWORK, FILE_DEVICE_SECURE_OPEN,
                                  FALSE, &sddl, &PFR_DEVICE_CLASS, &g_Device);
    if (!NT_SUCCESS(status)) {
        ExDeleteResourceLite(&g_Lock);
        g_LockReady = FALSE;
        return status;
    }
    status = IoCreateSymbolicLink(&link, &name);
    if (!NT_SUCCESS(status)) {
        IoDeleteDevice(g_Device);
        g_Device = NULL;
        ExDeleteResourceLite(&g_Lock);
        g_LockReady = FALSE;
        return status;
    }
    Driver->MajorFunction[IRP_MJ_CREATE] = PfrCreateClose;
    Driver->MajorFunction[IRP_MJ_CLOSE] = PfrCreateClose;
    Driver->MajorFunction[IRP_MJ_CLEANUP] = PfrCleanup;
    Driver->MajorFunction[IRP_MJ_DEVICE_CONTROL] = PfrDeviceControl;
    Driver->DriverUnload = PfrUnload;

    status = PfrCalloutInit(g_Device);
    if (!NT_SUCCESS(status)) {
        PfrUnload(Driver);
    }
    return status;
}
