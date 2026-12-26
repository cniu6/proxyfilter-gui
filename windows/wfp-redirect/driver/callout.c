/*
 * The ALE connect-redirect callout: outbound TCP connects of other processes
 * are pointed at ProxyFilter's loopback listener, with the original
 * destination and the app's PID attached as the redirect context.
 */
#include <ntddk.h>
#pragma warning(push)
#pragma warning(disable : 4201) /* nameless struct/union in the WFP headers */
#include <fwpsk.h>
#pragma warning(pop)
#include <fwpmk.h>
#include <ws2ipdef.h>
#include <in6addr.h>
#include "callout.h"
#include "shared.h"

#define PFR_POOL_TAG 'rfxP'

/* {0C5C2B4E-8E8B-4C46-9C0E-3A1F7D7B2A01} */
static const GUID PFR_PROVIDER =
    {0x0c5c2b4e, 0x8e8b, 0x4c46, {0x9c, 0x0e, 0x3a, 0x1f, 0x7d, 0x7b, 0x2a, 0x01}};
/* {0C5C2B4E-8E8B-4C46-9C0E-3A1F7D7B2A02} */
static const GUID PFR_SUBLAYER =
    {0x0c5c2b4e, 0x8e8b, 0x4c46, {0x9c, 0x0e, 0x3a, 0x1f, 0x7d, 0x7b, 0x2a, 0x02}};
/* {0C5C2B4E-8E8B-4C46-9C0E-3A1F7D7B2A04} */
static const GUID PFR_CALLOUT_V4 =
    {0x0c5c2b4e, 0x8e8b, 0x4c46, {0x9c, 0x0e, 0x3a, 0x1f, 0x7d, 0x7b, 0x2a, 0x04}};
/* {0C5C2B4E-8E8B-4C46-9C0E-3A1F7D7B2A06} */
static const GUID PFR_CALLOUT_V6 =
    {0x0c5c2b4e, 0x8e8b, 0x4c46, {0x9c, 0x0e, 0x3a, 0x1f, 0x7d, 0x7b, 0x2a, 0x06}};

static HANDLE g_RedirectHandle;
static HANDLE g_Engine;
static UINT32 g_CalloutV4;
static UINT32 g_CalloutV6;
/* Read by classify at DISPATCH_LEVEL; written only while no filter exists. */
static volatile LONG g_ProxyPid;
static volatile LONG g_Ports; /* Port4 | Port6 << 16 */

static BOOLEAN SkipV4(_In_ const UCHAR *a)
{
    return a[0] == 0 || a[0] == 127 || (a[0] == 169 && a[1] == 254) || a[0] >= 224;
}

static BOOLEAN SkipV6(_In_ const UCHAR *a)
{
    static const UCHAR zero[16] = {0};
    static const UCHAR v4mapped[12] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff};
    if (a[0] == 0xff || (a[0] == 0xfe && (a[1] & 0xc0) == 0x80)) {
        return TRUE; /* multicast, link-local */
    }
    if (RtlCompareMemory(a, zero, 15) == 15 && (a[15] == 0 || a[15] == 1)) {
        return TRUE; /* ::, ::1 */
    }
    if (RtlCompareMemory(a, v4mapped, 12) == 12) {
        return SkipV4(&a[12]); /* ::ffff:a.b.c.d on dual-stack AF_INET6 sockets */
    }
    return FALSE;
}

static VOID NTAPI PfrClassify(_In_ const FWPS_INCOMING_VALUES0 *In,
                              _In_ const FWPS_INCOMING_METADATA_VALUES0 *Meta,
                              _Inout_opt_ void *LayerData, _In_opt_ const void *ClassifyContext,
                              _In_ const FWPS_FILTER3 *Filter, _In_ UINT64 FlowContext,
                              _Inout_ FWPS_CLASSIFY_OUT0 *Out)
{
    UINT64 handle = 0;
    FWPS_CONNECT_REQUEST0 *req = NULL;
    PFR_CONTEXT *ctx;
    UINT32 proxy = (UINT32)g_ProxyPid;
    UINT32 ports = (UINT32)g_Ports;
    BOOLEAN v4 = In->layerId == FWPS_LAYER_ALE_CONNECT_REDIRECT_V4;
    UINT16 target = (UINT16)(v4 ? (ports & 0xffff) : (ports >> 16));
    UINT32 pid;
    UNREFERENCED_PARAMETER(LayerData);
    UNREFERENCED_PARAMETER(FlowContext);

    if (!(Out->rights & FWPS_RIGHT_ACTION_WRITE)) {
        return; /* a higher-priority filter already decided */
    }
    Out->actionType = FWP_ACTION_CONTINUE;
    if (proxy == 0 || target == 0 || ClassifyContext == NULL ||
        !FWPS_IS_METADATA_FIELD_PRESENT(Meta, FWPS_METADATA_FIELD_PROCESS_ID)) {
        return;
    }
    pid = (UINT32)Meta->processId;
    if (pid == proxy || pid <= 4) {
        return; /* the proxy itself, the idle process and System */
    }
    if (FWPS_IS_METADATA_FIELD_PRESENT(Meta, FWPS_METADATA_FIELD_REDIRECT_RECORD_HANDLE) &&
        FwpsQueryConnectionRedirectState0(Meta->redirectRecords, g_RedirectHandle, NULL) !=
            FWPS_CONNECTION_NOT_REDIRECTED) {
        return; /* already redirected, by us or by someone else */
    }
    if (v4) {
        UINT32 flags = In->incomingValue[FWPS_FIELD_ALE_CONNECT_REDIRECT_V4_FLAGS].value.uint32;
        UINT32 remote = In->incomingValue[FWPS_FIELD_ALE_CONNECT_REDIRECT_V4_IP_REMOTE_ADDRESS].value.uint32;
        UCHAR bytes[4] = {(UCHAR)(remote >> 24), (UCHAR)(remote >> 16), (UCHAR)(remote >> 8), (UCHAR)remote};
        if ((flags & FWP_CONDITION_FLAG_IS_LOOPBACK) != 0 || SkipV4(bytes)) {
            return; /* this host, link-local, multicast, broadcast */
        }
    } else {
        UINT32 flags = In->incomingValue[FWPS_FIELD_ALE_CONNECT_REDIRECT_V6_FLAGS].value.uint32;
        const FWP_BYTE_ARRAY16 *remote =
            In->incomingValue[FWPS_FIELD_ALE_CONNECT_REDIRECT_V6_IP_REMOTE_ADDRESS].value.byteArray16;
        if ((flags & FWP_CONDITION_FLAG_IS_LOOPBACK) != 0 || remote == NULL || SkipV6(remote->byteArray16)) {
            return;
        }
    }
    if (!NT_SUCCESS(FwpsAcquireClassifyHandle0((void *)ClassifyContext, 0, &handle))) {
        return;
    }
    if (!NT_SUCCESS(FwpsAcquireWritableLayerDataPointer0(handle, Filter->filterId, 0, (PVOID *)&req, Out)) ||
        req == NULL) {
        FwpsReleaseClassifyHandle0(handle);
        return;
    }
    if (req->remoteAddressAndPort.ss_family != (v4 ? AF_INET : AF_INET6)) {
        FwpsReleaseClassifyHandle0(handle);
        Out->actionType = FWP_ACTION_BLOCK;
        Out->rights &= ~FWPS_RIGHT_ACTION_WRITE;
        return;
    }
    ctx = (PFR_CONTEXT *)ExAllocatePoolZero(NonPagedPoolNx, sizeof(PFR_CONTEXT), PFR_POOL_TAG);
    if (ctx == NULL) {
        /* Fail closed on pool exhaustion rather than letting unredirected traffic leak. */
        FwpsReleaseClassifyHandle0(handle);
        Out->actionType = FWP_ACTION_BLOCK;
        Out->rights &= ~FWPS_RIGHT_ACTION_WRITE;
        return;
    }
    ctx->Magic = PFR_CONTEXT_MAGIC;
    ctx->Version = (USHORT)PFR_PROTOCOL_VERSION;
    ctx->ProcessId = pid;
    if (v4) {
        SOCKADDR_IN *sin = (SOCKADDR_IN *)&req->remoteAddressAndPort;
        RtlCopyMemory(ctx->Address, &sin->sin_addr, 4);
        ctx->Family = 4;
        ctx->Port = RtlUshortByteSwap(sin->sin_port);
        sin->sin_addr.s_addr = RtlUlongByteSwap(INADDR_LOOPBACK);
        sin->sin_port = RtlUshortByteSwap(target);
    } else {
        SOCKADDR_IN6 *sin6 = (SOCKADDR_IN6 *)&req->remoteAddressAndPort;
        RtlCopyMemory(ctx->Address, &sin6->sin6_addr, 16);
        ctx->Family = 6;
        ctx->Port = RtlUshortByteSwap(sin6->sin6_port);
        sin6->sin6_addr = in6addr_loopback;
        sin6->sin6_port = RtlUshortByteSwap(target);
        sin6->sin6_scope_id = 0;
    }
    req->localRedirectTargetPID = proxy;
    req->localRedirectHandle = g_RedirectHandle;
    /* WFP owns and frees the context from here on. */
    req->localRedirectContext = ctx;
    req->localRedirectContextSize = sizeof(*ctx);
    FwpsApplyModifiedLayerData0(handle, req, 0);
    FwpsReleaseClassifyHandle0(handle);
    Out->actionType = FWP_ACTION_PERMIT;
    Out->rights &= ~FWPS_RIGHT_ACTION_WRITE;
}

static NTSTATUS NTAPI PfrNotify(_In_ FWPS_CALLOUT_NOTIFY_TYPE Type, _In_ const GUID *FilterKey,
                                _Inout_ FWPS_FILTER3 *Filter)
{
    UNREFERENCED_PARAMETER(Type);
    UNREFERENCED_PARAMETER(FilterKey);
    UNREFERENCED_PARAMETER(Filter);
    return STATUS_SUCCESS;
}

static NTSTATUS Register(_In_ PDEVICE_OBJECT Device, _In_ const GUID *Key, _Out_ UINT32 *Id)
{
    FWPS_CALLOUT3 callout = {0};
    callout.calloutKey = *Key;
    callout.classifyFn = PfrClassify;
    callout.notifyFn = PfrNotify;
    return FwpsCalloutRegister3(Device, &callout, Id);
}

NTSTATUS PfrCalloutInit(_In_ PDEVICE_OBJECT Device)
{
    NTSTATUS status = FwpsRedirectHandleCreate0(&PFR_PROVIDER, 0, &g_RedirectHandle);
    if (NT_SUCCESS(status)) {
        status = Register(Device, &PFR_CALLOUT_V4, &g_CalloutV4);
    }
    if (NT_SUCCESS(status)) {
        status = Register(Device, &PFR_CALLOUT_V6, &g_CalloutV6);
    }
    return status;
}

static NTSTATUS AddLayer(_In_ const GUID *Layer, _In_ const GUID *Callout, _In_ PCWSTR Name)
{
    FWPM_CALLOUT0 callout = {0};
    FWPM_FILTER0 filter = {0};
    FWPM_FILTER_CONDITION0 tcp = {0};
    NTSTATUS status;

    callout.calloutKey = *Callout;
    callout.displayData.name = (PWSTR)Name;
    callout.applicableLayer = *Layer;
    status = FwpmCalloutAdd0(g_Engine, &callout, NULL, NULL);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    tcp.fieldKey = FWPM_CONDITION_IP_PROTOCOL;
    tcp.matchType = FWP_MATCH_EQUAL;
    tcp.conditionValue.type = FWP_UINT8;
    tcp.conditionValue.uint8 = IPPROTO_TCP;
    filter.displayData.name = (PWSTR)Name;
    filter.layerKey = *Layer;
    filter.subLayerKey = PFR_SUBLAYER;
    filter.weight.type = FWP_EMPTY;
    filter.numFilterConditions = 1;
    filter.filterCondition = &tcp;
    filter.action.type = FWP_ACTION_CALLOUT_UNKNOWN;
    filter.action.calloutKey = *Callout;
    return FwpmFilterAdd0(g_Engine, &filter, NULL, NULL);
}

NTSTATUS PfrCalloutStart(_In_ UINT32 ProxyPid, _In_ UINT16 Port4, _In_ UINT16 Port6)
{
    FWPM_SESSION0 session = {0};
    FWPM_SUBLAYER0 sublayer = {0};
    NTSTATUS status;

    if (g_Engine != NULL) {
        return STATUS_DEVICE_BUSY;
    }
    InterlockedExchange(&g_ProxyPid, (LONG)ProxyPid);
    InterlockedExchange(&g_Ports, (LONG)((UINT32)Port4 | ((UINT32)Port6 << 16)));
    /* Dynamic: closing the engine handle removes everything added below. */
    session.flags = FWPM_SESSION_FLAG_DYNAMIC;
    status = FwpmEngineOpen0(NULL, RPC_C_AUTHN_WINNT, NULL, &session, &g_Engine);
    if (!NT_SUCCESS(status)) {
        g_Engine = NULL;
        InterlockedExchange(&g_ProxyPid, 0);
        InterlockedExchange(&g_Ports, 0);
        return status;
    }
    status = FwpmTransactionBegin0(g_Engine, 0);
    if (NT_SUCCESS(status)) {
        sublayer.subLayerKey = PFR_SUBLAYER;
        sublayer.displayData.name = L"ProxyFilter connect redirect";
        sublayer.weight = 0x8000;
        status = FwpmSubLayerAdd0(g_Engine, &sublayer, NULL);
        if (NT_SUCCESS(status)) {
            status = AddLayer(&FWPM_LAYER_ALE_CONNECT_REDIRECT_V4, &PFR_CALLOUT_V4, L"ProxyFilter redirect v4");
        }
        if (NT_SUCCESS(status) && Port6 != 0) {
            status = AddLayer(&FWPM_LAYER_ALE_CONNECT_REDIRECT_V6, &PFR_CALLOUT_V6, L"ProxyFilter redirect v6");
        }
        status = NT_SUCCESS(status) ? FwpmTransactionCommit0(g_Engine) : status;
        if (!NT_SUCCESS(status)) {
            FwpmTransactionAbort0(g_Engine);
        }
    }
    if (!NT_SUCCESS(status)) {
        PfrCalloutStop();
    }
    return status;
}

VOID PfrCalloutStop(VOID)
{
    if (g_Engine != NULL) {
        FwpmEngineClose0(g_Engine);
        g_Engine = NULL;
    }
    InterlockedExchange(&g_ProxyPid, 0);
    InterlockedExchange(&g_Ports, 0);
}

VOID PfrCalloutUninit(VOID)
{
    NTSTATUS status;
    ULONG attempt;
    LARGE_INTEGER delay;

    PfrCalloutStop();
    delay.QuadPart = -10 * 1000 * 10; /* 10 ms relative */
    if (g_CalloutV4 != 0) {
        status = STATUS_DEVICE_BUSY;
        for (attempt = 0; attempt < 50; ++attempt) {
            status = FwpsCalloutUnregisterById0(g_CalloutV4);
            if (status != STATUS_DEVICE_BUSY) {
                break;
            }
            KeDelayExecutionThread(KernelMode, FALSE, &delay);
        }
        if (NT_SUCCESS(status)) {
            g_CalloutV4 = 0;
        }
    }
    if (g_CalloutV6 != 0) {
        status = STATUS_DEVICE_BUSY;
        for (attempt = 0; attempt < 50; ++attempt) {
            status = FwpsCalloutUnregisterById0(g_CalloutV6);
            if (status != STATUS_DEVICE_BUSY) {
                break;
            }
            KeDelayExecutionThread(KernelMode, FALSE, &delay);
        }
        if (NT_SUCCESS(status)) {
            g_CalloutV6 = 0;
        }
    }
    /* Only destroy the redirect handle after both callouts are fully unregistered. */
    if (g_CalloutV4 == 0 && g_CalloutV6 == 0 && g_RedirectHandle != NULL) {
        FwpsRedirectHandleDestroy0(g_RedirectHandle);
        g_RedirectHandle = NULL;
    }
}
