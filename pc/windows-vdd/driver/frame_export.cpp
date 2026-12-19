// frame_export.cpp - OPTIONAL shared-surface frame export.
//
// Off by default (UBD_VDD_CONFIG_FRAME_EXPORT). When on, every frame the swap
// chain processor acquires is copied to a keyed-mutex shared texture that a
// capture process can open by name, for a later zero-copy capture path that
// does not go through desktop duplication. Nothing else in the driver depends
// on this file; with the flag clear no object here is ever created.
//
// Per monitor (N = ConnectorIndex), all in the Global\ namespace:
//   UberDisplayVdd.Frame.N       shared D3D11 texture (NT handle, keyed mutex, key 0)
//   UberDisplayVdd.FrameEvent.N  auto-reset event, set after each copied frame
//   UberDisplayVdd.FrameInfo.N   read-only file mapping holding UBD_VDD_FRAME_INFO
// The consumer reads FrameInfo, creates a D3D11 device on AdapterLuid, opens
// the texture with ID3D11Device1::OpenSharedResourceByName, waits on the
// event, then AcquireSync(0) / use / ReleaseSync(0). When Generation changes
// the texture was recreated (mode change) and must be reopened.
#include "driver.h"

#include <sddl.h>
#include <cwchar>

using Microsoft::WRL::ComPtr;

namespace ubd {

namespace {

// SYSTEM and administrators: full. Interactive users: read / wait only.
struct SecurityAttributes {
    SECURITY_ATTRIBUTES sa = {};
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    explicit SecurityAttributes(const wchar_t* sddl) {
        if (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &descriptor, nullptr)) {
            sa.nLength = sizeof(sa);
            sa.lpSecurityDescriptor = descriptor;
            sa.bInheritHandle = FALSE;
        }
    }
    ~SecurityAttributes() {
        if (descriptor) LocalFree(descriptor);
    }
    SECURITY_ATTRIBUTES* get() { return descriptor ? &sa : nullptr; }
};

// 0x00100001 = SYNCHRONIZE | EVENT_QUERY_STATE; 0x00020004 = READ_CONTROL | SECTION_MAP_READ.
const wchar_t kEventSddl[] = L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100001;;;IU)";
const wchar_t kSectionSddl[] = L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00020004;;;IU)";
const wchar_t kTextureSddl[] = L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

} // namespace

FrameExporter::FrameExporter(uint32_t slot, ComPtr<ID3D11Device> device, ComPtr<ID3D11DeviceContext> context,
                             LUID adapterLuid)
    : m_slot(slot), m_device(std::move(device)), m_context(std::move(context)), m_adapterLuid(adapterLuid) {}

FrameExporter::~FrameExporter() {
    if (m_info) UnmapViewOfFile(m_info);
    if (m_mapping) CloseHandle(m_mapping);
    if (m_event) CloseHandle(m_event);
    if (m_textureHandle) CloseHandle(m_textureHandle);
}

bool FrameExporter::EnsureObjects() {
    if (m_info && m_event) return true;
    wchar_t name[96];

    if (!m_event) {
        SecurityAttributes sa(kEventSddl);
        if (!sa.get()) return false;
        swprintf_s(name, UBD_VDD_FRAME_EVENT_NAME_FMT, m_slot);
        m_event = CreateEventW(sa.get(), FALSE, FALSE, name);
        if (!m_event) {
            Log(LogLevel::Warning, "slot %u: frame export event failed (%lu)", m_slot, GetLastError());
            return false;
        }
    }
    if (!m_info) {
        SecurityAttributes sa(kSectionSddl);
        if (!sa.get()) return false;
        swprintf_s(name, UBD_VDD_FRAME_INFO_NAME_FMT, m_slot);
        m_mapping = CreateFileMappingW(INVALID_HANDLE_VALUE, sa.get(), PAGE_READWRITE, 0, sizeof(UBD_VDD_FRAME_INFO), name);
        if (!m_mapping) {
            Log(LogLevel::Warning, "slot %u: frame export mapping failed (%lu)", m_slot, GetLastError());
            return false;
        }
        m_info = static_cast<UBD_VDD_FRAME_INFO*>(MapViewOfFile(m_mapping, FILE_MAP_WRITE, 0, 0, sizeof(UBD_VDD_FRAME_INFO)));
        if (!m_info) return false;
        ZeroMemory(m_info, sizeof(*m_info));
        m_info->Size = sizeof(UBD_VDD_FRAME_INFO);
        m_info->Version = UBD_VDD_FRAME_INFO_VERSION;
    }
    return true;
}

bool FrameExporter::EnsureTexture(const D3D11_TEXTURE2D_DESC& source) {
    if (m_texture && m_desc.Width == source.Width && m_desc.Height == source.Height && m_desc.Format == source.Format) {
        return true;
    }
    m_mutex.Reset();
    m_texture.Reset();
    if (m_textureHandle) {
        CloseHandle(m_textureHandle);
        m_textureHandle = nullptr;
    }

    D3D11_TEXTURE2D_DESC desc = {};
    desc.Width = source.Width;
    desc.Height = source.Height;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = source.Format;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET;
    desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
    HRESULT hr = m_device->CreateTexture2D(&desc, nullptr, &m_texture);
    if (FAILED(hr)) return false;

    ComPtr<IDXGIResource1> resource;
    hr = m_texture.As(&resource);
    if (FAILED(hr)) return false;
    hr = m_texture.As(&m_mutex);
    if (FAILED(hr)) return false;

    SecurityAttributes sa(kTextureSddl);
    if (!sa.get()) return false;
    wchar_t name[96];
    swprintf_s(name, UBD_VDD_FRAME_TEXTURE_NAME_FMT, m_slot);
    hr = resource->CreateSharedHandle(sa.get(), DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE, name,
                                      &m_textureHandle);
    if (FAILED(hr)) {
        Log(LogLevel::Warning, "slot %u: frame export shared handle failed (hr=0x%08lx)", m_slot,
            static_cast<unsigned long>(hr));
        return false;
    }

    m_desc = desc;
    ++m_generation;
    m_info->Width = desc.Width;
    m_info->Height = desc.Height;
    m_info->DxgiFormat = static_cast<uint32_t>(desc.Format);
    m_info->AdapterLuidLow = m_adapterLuid.LowPart;
    m_info->AdapterLuidHigh = m_adapterLuid.HighPart;
    m_info->Generation = m_generation;
    return true;
}

void FrameExporter::OnFrame(IDXGIResource* surface, uint32_t colorSpace) {
    if (m_failed) return;
    ComPtr<ID3D11Texture2D> source;
    if (FAILED(surface->QueryInterface(IID_PPV_ARGS(&source)))) return;
    D3D11_TEXTURE2D_DESC sourceDesc = {};
    source->GetDesc(&sourceDesc);

    if (!EnsureObjects() || !EnsureTexture(sourceDesc)) {
        // Do not retry every frame; the export stays off until the next swap chain.
        m_failed = true;
        Log(LogLevel::Warning, "slot %u: frame export disabled for this swap chain", m_slot);
        return;
    }

    // A consumer that holds the mutex makes us drop this frame, never wait:
    // the swap chain must keep moving.
    if (m_mutex->AcquireSync(0, 0) != S_OK) return;
    m_context->CopyResource(m_texture.Get(), source.Get());
    m_mutex->ReleaseSync(0);
    m_context->Flush();

    ++m_frameNumber;
    LARGE_INTEGER qpc = {};
    QueryPerformanceCounter(&qpc);
    m_info->ColorSpace = colorSpace;
    m_info->QpcLow = qpc.LowPart;
    m_info->QpcHigh = static_cast<uint32_t>(qpc.HighPart);
    m_info->FrameNumberHigh = static_cast<uint32_t>(m_frameNumber >> 32);
    m_info->FrameNumberLow = static_cast<uint32_t>(m_frameNumber);
    SetEvent(m_event);
}

} // namespace ubd
