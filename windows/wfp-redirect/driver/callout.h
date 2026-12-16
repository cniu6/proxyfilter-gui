#pragma once

#include <ntddk.h>

/* Register the callouts and the redirect handle. Filters are added on start. */
NTSTATUS PfrCalloutInit(_In_ PDEVICE_OBJECT Device);
/* Add the dynamic-session filters that send TCP connects to the proxy ports. */
NTSTATUS PfrCalloutStart(_In_ UINT32 ProxyPid, _In_ UINT16 Port4, _In_ UINT16 Port6);
/* Close the dynamic session; WFP removes every filter it added. */
VOID PfrCalloutStop(VOID);
/* Stop, then unregister the callouts and destroy the redirect handle. */
VOID PfrCalloutUninit(VOID);
