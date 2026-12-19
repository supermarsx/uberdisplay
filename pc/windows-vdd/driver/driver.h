// driver.h - shared declarations of the UberDisplay indirect display driver.
//
// UMDF 2 + IddCx. Built against the IddCx 1.10 headers with
// IDDCX_MINIMUM_VERSION_REQUIRED=4, so every DDI newer than 1.4 is used only
// behind IDD_IS_FUNCTION_AVAILABLE / IDD_IS_FIELD_AVAILABLE.
#pragma once

#define NOMINMAX
#include <windows.h>
#include <bugcodes.h>
#include <wudfwdm.h>
#include <wdf.h>
#include <iddcx.h>

#include <d3d11_4.h>
#include <dxgi1_5.h>
#include <wrl/client.h>

#include <atomic>
#include <memory>
#include <vector>

#include "../core/ubd_core.h"

namespace ubd {

// ---- logging (ETW TraceLogging provider "UberDisplay.Vdd" + debugger output) ----
enum class LogLevel { Error = 2, Warning = 3, Info = 4, Verbose = 5 };
void LogInit();
void LogShutdown();
void Log(LogLevel level, _Printf_format_string_ const char* format, ...);

// ---- optional shared-surface export (frame_export.cpp) -----------------------
class FrameExporter {
public:
    FrameExporter(uint32_t slot, Microsoft::WRL::ComPtr<ID3D11Device> device,
                  Microsoft::WRL::ComPtr<ID3D11DeviceContext> context, LUID adapterLuid);
    ~FrameExporter();
    FrameExporter(const FrameExporter&) = delete;
    FrameExporter& operator=(const FrameExporter&) = delete;

    // Copies the acquired desktop surface to the shared texture and signals
    // the frame event. Failures only disable the export, never the swap chain.
    void OnFrame(IDXGIResource* surface, uint32_t colorSpace);

private:
    bool EnsureObjects();
    bool EnsureTexture(const D3D11_TEXTURE2D_DESC& source);

    uint32_t m_slot;
    Microsoft::WRL::ComPtr<ID3D11Device> m_device;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> m_context;
    LUID m_adapterLuid;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> m_texture;
    Microsoft::WRL::ComPtr<IDXGIKeyedMutex> m_mutex;
    HANDLE m_textureHandle = nullptr;
    HANDLE m_event = nullptr;
    HANDLE m_mapping = nullptr;
    UBD_VDD_FRAME_INFO* m_info = nullptr;
    D3D11_TEXTURE2D_DESC m_desc = {};
    uint32_t m_generation = 0;
    uint64_t m_frameNumber = 0;
    bool m_failed = false;
};

// ---- swap-chain processing (swapchain.cpp) ------------------------------------
struct SwapChainOptions {
    uint32_t slot = 0;
    bool useBuffer2 = false;   // adapter runs with IDDCX_ADAPTER_FLAGS_CAN_PROCESS_FP16
    bool frameExport = false;
};

// Owns one thread that drains the swap chain IddCx assigned to a monitor.
class SwapChainProcessor {
public:
    // Returns nullptr when no Direct3D device can be made on `renderAdapter`.
    static std::unique_ptr<SwapChainProcessor> Create(IDDCX_SWAPCHAIN swapChain, LUID renderAdapter,
                                                      HANDLE nextSurfaceAvailable, const SwapChainOptions& options,
                                                      std::atomic<uint64_t>* frameCounter);
    ~SwapChainProcessor(); // signals the thread and waits for it
    SwapChainProcessor(const SwapChainProcessor&) = delete;
    SwapChainProcessor& operator=(const SwapChainProcessor&) = delete;

private:
    SwapChainProcessor() = default;
    static DWORD CALLBACK ThreadProc(LPVOID argument);
    void Run();
    void RunCore();

    IDDCX_SWAPCHAIN m_swapChain = nullptr;
    HANDLE m_nextSurfaceAvailable = nullptr; // owned by IddCx
    HANDLE m_terminate = nullptr;
    HANDLE m_thread = nullptr;
    LUID m_renderAdapter = {};
    SwapChainOptions m_options;
    std::atomic<uint64_t>* m_frameCounter = nullptr;
    Microsoft::WRL::ComPtr<ID3D11Device> m_device;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> m_context;
    std::unique_ptr<FrameExporter> m_exporter;
};

// ---- monitor and device state (driver.cpp) --------------------------------------
struct MonitorRecord {
    MonitorRecord() { InitializeSRWLock(&lock); }

    // Fixed after creation.
    uint32_t slot = 0;
    Identity identity = {};

    // Guarded by DeviceState::stateLock.
    IDDCX_MONITOR monitor = nullptr;
    bool arrived = false;
    LUID osAdapterLuid = {};
    UINT osTargetId = 0;

    // Guarded by `lock`.
    SRWLOCK lock;
    UBD_VDD_ADD_MONITOR spec = {};
    bool hdr = false;                               // arrived with an HDR description
    uint8_t edid[kEdidMaxSize] = {};
    size_t edidSize = 0;
    UBD_VDD_MODE modes[UBD_VDD_MAX_TARGET_MODES] = {}; // reported as monitor and as target modes
    uint32_t modeCount = 0;
    UBD_VDD_MODE current = {};                      // committed mode, zero when inactive
    LUID renderAdapterLuid = {};
    std::unique_ptr<SwapChainProcessor> processor;
    HANDLE cursorEvent = nullptr;

    std::atomic<uint64_t> frames{0};

    ~MonitorRecord() {
        processor.reset();
        if (cursorEvent) CloseHandle(cursorEvent);
    }
};

struct DeviceState {
    DeviceState() {
        InitializeSRWLock(&stateLock);
        InitializeCriticalSection(&controlLock);
    }
    ~DeviceState() { DeleteCriticalSection(&controlLock); }

    WDFDEVICE device = nullptr;

    // Serializes everything that changes the monitor set: IOCTLs, adapter
    // start and power transitions. Never taken inside a mode / swap-chain
    // callback, so it may be held across IddCx calls.
    CRITICAL_SECTION controlLock;

    // Guards the members below. Held only briefly and never across an IddCx
    // call, because IddCx may call back into the driver on another thread.
    SRWLOCK stateLock;
    IDDCX_ADAPTER adapter = nullptr;
    bool adapterReady = false;
    std::vector<std::shared_ptr<MonitorRecord>> monitors;
    UBD_VDD_CONFIG config = {};

    // Fixed at device add.
    bool hdrAvailable = false; // IddCx has the 1.10 HDR DDIs
    bool hdrActive = false;    // adapter created with CAN_PROCESS_FP16
    ULONG iddCxVersion = 0;
};

} // namespace ubd
