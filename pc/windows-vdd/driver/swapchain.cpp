// swapchain.cpp - one processing thread per assigned swap chain.
//
// The host captures a virtual monitor through desktop duplication like any
// other display, so this thread only has to keep the swap chain moving:
// acquire the next desktop surface, (optionally) copy it to the shared export
// texture, release it, and tell IddCx the frame is done. The loop follows the
// Microsoft IddCx sample: IddCxSwapChainSetDevice, then
// ReleaseAndAcquireBuffer / FinishedProcessingFrame until the swap chain is
// abandoned or the processor is destroyed.
#include "driver.h"

#include <avrt.h>

using Microsoft::WRL::ComPtr;

namespace ubd {

static HRESULT CreateDeviceOnAdapter(LUID luid, ComPtr<ID3D11Device>* device, ComPtr<ID3D11DeviceContext>* context) {
    ComPtr<IDXGIFactory5> factory;
    HRESULT hr = CreateDXGIFactory2(0, IID_PPV_ARGS(&factory));
    if (FAILED(hr)) return hr;
    ComPtr<IDXGIAdapter1> adapter;
    hr = factory->EnumAdapterByLuid(luid, IID_PPV_ARGS(&adapter));
    if (FAILED(hr)) return hr;
    // The device must be on the render adapter IddCx named, at any feature
    // level that adapter offers.
    return D3D11CreateDevice(adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                             nullptr, 0, D3D11_SDK_VERSION, device->ReleaseAndGetAddressOf(), nullptr,
                             context->ReleaseAndGetAddressOf());
}

std::unique_ptr<SwapChainProcessor> SwapChainProcessor::Create(IDDCX_SWAPCHAIN swapChain, LUID renderAdapter,
                                                               HANDLE nextSurfaceAvailable,
                                                               const SwapChainOptions& options,
                                                               std::atomic<uint64_t>* frameCounter) {
    std::unique_ptr<SwapChainProcessor> p(new (std::nothrow) SwapChainProcessor());
    if (!p) return nullptr;

    HRESULT hr = CreateDeviceOnAdapter(renderAdapter, &p->m_device, &p->m_context);
    if (FAILED(hr)) {
        Log(LogLevel::Error, "slot %u: no Direct3D device on render adapter %08lx:%08lx (hr=0x%08lx)", options.slot,
            static_cast<unsigned long>(renderAdapter.HighPart), renderAdapter.LowPart, static_cast<unsigned long>(hr));
        return nullptr;
    }

    p->m_swapChain = swapChain;
    p->m_renderAdapter = renderAdapter;
    p->m_nextSurfaceAvailable = nextSurfaceAvailable;
    p->m_options = options;
    p->m_frameCounter = frameCounter;
    p->m_terminate = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (!p->m_terminate) return nullptr;
    if (options.frameExport) {
        p->m_exporter.reset(new (std::nothrow) FrameExporter(options.slot, p->m_device, p->m_context, renderAdapter));
    }
    p->m_thread = CreateThread(nullptr, 0, ThreadProc, p.get(), 0, nullptr);
    if (!p->m_thread) {
        Log(LogLevel::Error, "slot %u: CreateThread failed (%lu)", options.slot, GetLastError());
        return nullptr;
    }
    return p;
}

SwapChainProcessor::~SwapChainProcessor() {
    if (m_terminate) SetEvent(m_terminate);
    if (m_thread) {
        WaitForSingleObject(m_thread, INFINITE);
        CloseHandle(m_thread);
    }
    if (m_terminate) CloseHandle(m_terminate);
}

DWORD CALLBACK SwapChainProcessor::ThreadProc(LPVOID argument) {
    static_cast<SwapChainProcessor*>(argument)->Run();
    return 0;
}

void SwapChainProcessor::Run() {
    // Register with MMCSS so frame processing keeps up with the compositor.
    DWORD taskIndex = 0;
    HANDLE mmcss = AvSetMmThreadCharacteristicsW(L"Distribution", &taskIndex);

    RunCore();

    // Always delete the swap-chain object when the loop ends: that is what
    // tells the OS to hand out a new swap chain if the path is still active.
    WdfObjectDelete(reinterpret_cast<WDFOBJECT>(m_swapChain));
    m_swapChain = nullptr;
    m_exporter.reset();

    if (mmcss) AvRevertMmThreadCharacteristics(mmcss);
}

void SwapChainProcessor::RunCore() {
    ComPtr<IDXGIDevice> dxgiDevice;
    HRESULT hr = m_device.As(&dxgiDevice);
    if (FAILED(hr)) return;

    IDARG_IN_SWAPCHAINSETDEVICE setDevice = {};
    setDevice.pDevice = dxgiDevice.Get();
    hr = IddCxSwapChainSetDevice(m_swapChain, &setDevice);
    if (FAILED(hr)) {
        Log(LogLevel::Error, "slot %u: IddCxSwapChainSetDevice failed (hr=0x%08lx)", m_options.slot,
            static_cast<unsigned long>(hr));
        return;
    }

    for (;;) {
        ComPtr<IDXGIResource> surface;
        uint32_t colorSpace = 0;

        if (m_options.useBuffer2) {
            // An adapter that reports CAN_PROCESS_FP16 must use the *2 call.
            IDARG_IN_RELEASEANDACQUIREBUFFER2 in = {};
            in.Size = sizeof(in);
            in.AcquireSystemMemoryBuffer = FALSE;
            IDARG_OUT_RELEASEANDACQUIREBUFFER2 out = {};
            hr = IddCxSwapChainReleaseAndAcquireBuffer2(m_swapChain, &in, &out);
            if (SUCCEEDED(hr)) {
                surface.Attach(out.MetaData.pSurface);
                colorSpace = static_cast<uint32_t>(out.MetaData.SurfaceColorSpace);
            }
        } else {
            IDARG_OUT_RELEASEANDACQUIREBUFFER out = {};
            hr = IddCxSwapChainReleaseAndAcquireBuffer(m_swapChain, &out);
            if (SUCCEEDED(hr)) surface.Attach(out.MetaData.pSurface);
        }

        if (hr == E_PENDING) {
            // No new frame yet: wait for the next one or for shutdown.
            HANDLE handles[] = {m_nextSurfaceAvailable, m_terminate};
            const DWORD wait = WaitForMultipleObjects(ARRAYSIZE(handles), handles, FALSE, 16);
            if (wait == WAIT_OBJECT_0 || wait == WAIT_TIMEOUT) continue;
            if (wait == WAIT_OBJECT_0 + 1) break; // asked to stop
            Log(LogLevel::Error, "slot %u: wait failed (%lu)", m_options.slot, GetLastError());
            break;
        }
        if (FAILED(hr)) {
            // The swap chain was abandoned (mode change, monitor departure).
            Log(LogLevel::Info, "slot %u: swap chain ended (hr=0x%08lx)", m_options.slot,
                static_cast<unsigned long>(hr));
            break;
        }

        if (m_exporter && surface) m_exporter->OnFrame(surface.Get(), colorSpace);

        // Release the surface before reporting the frame as finished; the
        // next ReleaseAndAcquireBuffer call returns it to the OS.
        surface.Reset();
        hr = IddCxSwapChainFinishedProcessingFrame(m_swapChain);
        if (FAILED(hr)) break;
        if (m_frameCounter) m_frameCounter->fetch_add(1, std::memory_order_relaxed);

        // Under a continuous stream of frames E_PENDING may not come for a
        // while, so look at the stop request here too.
        if (WaitForSingleObject(m_terminate, 0) == WAIT_OBJECT_0) break;
    }
}

} // namespace ubd
