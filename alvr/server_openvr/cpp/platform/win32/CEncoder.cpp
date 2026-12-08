#include "CEncoder.h"

#include "alvr_server/bindings.h"

#include <dxgi.h>

namespace {

enum class GpuVendor { Nvidia, Amd, Intel, Other, Unknown };

const char* GpuVendorName(GpuVendor vendor) {
    switch (vendor) {
    case GpuVendor::Nvidia:
        return "NVIDIA";
    case GpuVendor::Amd:
        return "AMD";
    case GpuVendor::Intel:
        return "Intel";
    case GpuVendor::Other:
        return "other";
    default:
        return "unknown";
    }
}

GpuVendor VendorFromId(uint32_t vendorId) {
    switch (vendorId) {
    case 0x10DE: // NVIDIA
        return GpuVendor::Nvidia;
    case 0x1002: // AMD
    case 0x1022: // AMD (legacy)
        return GpuVendor::Amd;
    case 0x8086: // Intel
        return GpuVendor::Intel;
    default:
        return GpuVendor::Other;
    }
}

struct GpuVendors {
    // Vendor of the adapter the encoder renders on (the one of the D3D11 device).
    GpuVendor rendering;
    // Whether a dedicated NVIDIA/AMD adapter is installed in the system.
    bool hasNvidia;
    bool hasAmd;
};

GpuVendors DetectGpuVendors(std::shared_ptr<CD3DRender> d3dRender) {
    GpuVendors vendors = { GpuVendor::Unknown, false, false };

    ID3D11Device* device = d3dRender ? d3dRender->GetDevice() : nullptr;
    if (device == nullptr)
        return vendors;

    ComPtr<IDXGIDevice> dxgiDevice;
    if (FAILED(device->QueryInterface(IID_PPV_ARGS(&dxgiDevice))))
        return vendors;

    ComPtr<IDXGIAdapter> adapter;
    if (FAILED(dxgiDevice->GetAdapter(&adapter)))
        return vendors;

    DXGI_ADAPTER_DESC adapterDesc = {};
    if (SUCCEEDED(adapter->GetDesc(&adapterDesc)))
        vendors.rendering = VendorFromId(adapterDesc.VendorId);

    // Enumerate every adapter to know if a dedicated GPU exists in the system, even when the
    // encoder device was created on a different (e.g. integrated) adapter.
    ComPtr<IDXGIFactory> factory;
    if (SUCCEEDED(adapter->GetParent(IID_PPV_ARGS(&factory)))) {
        for (UINT index = 0;; index++) {
            ComPtr<IDXGIAdapter> systemAdapter;
            if (factory->EnumAdapters(index, &systemAdapter) == DXGI_ERROR_NOT_FOUND)
                break;

            DXGI_ADAPTER_DESC systemDesc = {};
            if (FAILED(systemAdapter->GetDesc(&systemDesc)))
                continue;

            switch (VendorFromId(systemDesc.VendorId)) {
            case GpuVendor::Nvidia:
                vendors.hasNvidia = true;
                break;
            case GpuVendor::Amd:
                vendors.hasAmd = true;
                break;
            default:
                break;
            }
        }
    }

    return vendors;
}

// AeroVibe VR: the candidate encoder is kept local and only published to the caller after a
// successful Initialize(). A half-initialized encoder left in CEncoder::m_videoEncoder used to
// crash vrserver.exe, because Start()/Shutdown() later touched null handles (e.g. the VPL
// session, which is null after a failed MFXCreateSession()).
template <typename Encoder>
bool TryInitializeEncoder(
    const char* name,
    std::shared_ptr<CD3DRender> d3dRender,
    uint32_t width,
    uint32_t height,
    Exception& errorOut,
    std::shared_ptr<VideoEncoder>& encoderOut
) {
    Debug("Try to use %s.\n", name);
    try {
        auto encoder = std::make_shared<Encoder>(d3dRender, width, height);
        encoder->Initialize();
        encoderOut = encoder;
        return true;
    } catch (Exception e) {
        errorOut = e;
        return false;
    }
}

} // namespace

CEncoder::CEncoder()
    : m_bExiting(false)
    , m_targetTimestampNs(0) {
    m_encodeFinished.Set();
}

CEncoder::~CEncoder() {
    if (m_videoEncoder) {
        m_videoEncoder->Shutdown();
        m_videoEncoder.reset();
    }
}

void CEncoder::Initialize(std::shared_ptr<CD3DRender> d3dRender) {
    m_FrameRender = std::make_shared<FrameRender>(d3dRender);
    m_FrameRender->Startup();
    uint32_t encoderWidth, encoderHeight;
    m_FrameRender->GetEncodingResolution(&encoderWidth, &encoderHeight);

    const bool hevc_requested = Settings_Instance()->m_codec == ALVR_CODEC_HEVC;
    std::string hevc_error;

    try {
        InitializeEncoders(d3dRender, encoderWidth, encoderHeight);
        return;
    } catch (Exception e) {
        // AeroVibe VR: a failing HEVC configuration used to abort the whole stream and to pop up
        // an error dialog. Only H.265 is retried: H.264 has the fewest requirements (8 bit, a
        // 4096 px frame limit) and is the configuration this GPU is most likely to accept.
        if (!hevc_requested)
            throw;

        hevc_error = e.what();
        Warn("HEVC (H.265) encoder initialization failed: %s\n", hevc_error.c_str());
    }

    // The encoder constructors copy the codec out of Settings_Instance(), so the downgrade has to
    // be published before the retry. It also keeps NAL parsing and every later codec decision in
    // this process on H.264, which is the codec the client is told when it asks for the decoder
    // configuration. There is no dialog on purpose: the stream simply continues with H.264.
    Settings_SetEffectiveCodec(ALVR_CODEC_H264);

    Warn("Falling back to H.264 for this session.\n");

    try {
        InitializeEncoders(d3dRender, encoderWidth, encoderHeight);
    } catch (Exception e) {
        throw MakeException(
            "HEVC encoder initialization failed: %s\nH.264 fallback failed too: %s",
            hevc_error.c_str(),
            e.what()
        );
    }

    Warn(
        "Streaming continues with H.264 instead of HEVC at %dx%d. Restart SteamVR to try HEVC "
        "again.\n",
        encoderWidth,
        encoderHeight
    );
}

void CEncoder::InitializeEncoders(
    std::shared_ptr<CD3DRender> d3dRender, uint32_t encoderWidth, uint32_t encoderHeight
) {
    Exception vplException;
    Exception vceException;
    Exception nvencException;
#ifdef ALVR_GPL
    Exception swException;

    if (Settings_Instance()->m_forceSwEncoding) {
        if (TryInitializeEncoder<VideoEncoderSW>(
                "VideoEncoderSW",
                d3dRender,
                encoderWidth,
                encoderHeight,
                swException,
                m_videoEncoder
            ))
            return;
    }
#endif

    const GpuVendors gpus = DetectGpuVendors(d3dRender);
    Info(
        "Detected rendering GPU vendor: %s (NVIDIA adapter in system: %s, AMD adapter in "
        "system: %s).\n",
        GpuVendorName(gpus.rendering),
        gpus.hasNvidia ? "yes" : "no",
        gpus.hasAmd ? "yes" : "no"
    );

    // AeroVibe VR: the Intel (VPL/MFX) encoder only works on Intel adapters. On NVIDIA/AMD
    // machines MFXCreateSession() fails with -9, so VPL is never attempted there.
    const bool vplAvailable
        = gpus.rendering != GpuVendor::Nvidia && gpus.rendering != GpuVendor::Amd;
    if (!vplAvailable) {
        Info(
            "Intel VPL encoder disabled: %s is the rendering GPU.\n", GpuVendorName(gpus.rendering)
        );
    }

    // Dedicated hardware encoders go first and always match the rendering GPU.
    if (gpus.rendering == GpuVendor::Nvidia) {
        if (TryInitializeEncoder<VideoEncoderNVENC>(
                "VideoEncoderNVENC",
                d3dRender,
                encoderWidth,
                encoderHeight,
                nvencException,
                m_videoEncoder
            ))
            return;
        if (TryInitializeEncoder<VideoEncoderAMF>(
                "VideoEncoderAMF",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vceException,
                m_videoEncoder
            ))
            return;
    } else if (gpus.rendering == GpuVendor::Amd) {
        if (TryInitializeEncoder<VideoEncoderAMF>(
                "VideoEncoderAMF",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vceException,
                m_videoEncoder
            ))
            return;
        if (TryInitializeEncoder<VideoEncoderNVENC>(
                "VideoEncoderNVENC",
                d3dRender,
                encoderWidth,
                encoderHeight,
                nvencException,
                m_videoEncoder
            ))
            return;
    } else if (gpus.rendering == GpuVendor::Intel) {
        if (TryInitializeEncoder<VideoEncoderVPL>(
                "VideoEncoderVPL",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vplException,
                m_videoEncoder
            ))
            return;
        if (TryInitializeEncoder<VideoEncoderNVENC>(
                "VideoEncoderNVENC",
                d3dRender,
                encoderWidth,
                encoderHeight,
                nvencException,
                m_videoEncoder
            ))
            return;
        if (TryInitializeEncoder<VideoEncoderAMF>(
                "VideoEncoderAMF",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vceException,
                m_videoEncoder
            ))
            return;
    } else {
        // Unknown vendor: keep the legacy order, but the Intel encoder is still tried last.
        if (TryInitializeEncoder<VideoEncoderAMF>(
                "VideoEncoderAMF",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vceException,
                m_videoEncoder
            ))
            return;
        if (TryInitializeEncoder<VideoEncoderNVENC>(
                "VideoEncoderNVENC",
                d3dRender,
                encoderWidth,
                encoderHeight,
                nvencException,
                m_videoEncoder
            ))
            return;
        if (vplAvailable
            && TryInitializeEncoder<VideoEncoderVPL>(
                "VideoEncoderVPL",
                d3dRender,
                encoderWidth,
                encoderHeight,
                vplException,
                m_videoEncoder
            ))
            return;
    }

#ifdef ALVR_GPL
    if (TryInitializeEncoder<VideoEncoderSW>(
            "VideoEncoderSW", d3dRender, encoderWidth, encoderHeight, swException, m_videoEncoder
        ))
        return;

    throw MakeException(
        "All VideoEncoder are not available. VCE: %s, NVENC: %s, VPL: %s, SW: %s",
        vceException.what(),
        nvencException.what(),
        vplException.what(),
        swException.what()
    );
#else
    throw MakeException(
        "All VideoEncoder are not available. VCE: %s, NVENC: %s, VPL: %s",
        vceException.what(),
        nvencException.what(),
        vplException.what()
    );
#endif
}

void CEncoder::SetViewParams(
    vr::HmdRect2_t projLeft,
    vr::HmdMatrix34_t eyeToHeadLeft,
    vr::HmdRect2_t projRight,
    vr::HmdMatrix34_t eyeToHeadRight
) {
    m_FrameRender->SetViewParams(projLeft, eyeToHeadLeft, projRight, eyeToHeadRight);
}

bool CEncoder::CopyToStaging(
    ID3D11Texture2D* pTexture[][2],
    vr::VRTextureBounds_t bounds[][2],
    vr::HmdMatrix34_t poses[],
    int layerCount,
    bool recentering,
    uint64_t presentationTime,
    uint64_t targetTimestampNs,
    const std::string& message,
    const std::string& debugText
) {
    m_presentationTime = presentationTime;
    m_targetTimestampNs = targetTimestampNs;
    m_FrameRender->Startup();

    m_FrameRender->RenderFrame(
        pTexture, bounds, poses, layerCount, recentering, targetTimestampNs, message, debugText
    );
    return true;
}

void CEncoder::Run() {
    Debug("CEncoder: Start thread. Id=%d\n", GetCurrentThreadId());
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_MOST_URGENT);

    while (!m_bExiting) {
        m_newFrameReady.Wait();
        if (m_bExiting)
            break;

        if (m_videoEncoder && m_FrameRender->GetTexture()) {
            m_videoEncoder->Transmit(
                m_FrameRender->GetTexture().Get(),
                m_presentationTime,
                m_targetTimestampNs,
                m_scheduler.CheckIDRInsertion()
            );
        }

        m_encodeFinished.Set();
    }
}

void CEncoder::Stop() {
    m_bExiting = true;
    m_newFrameReady.Set();
    Join();
    m_FrameRender.reset();
}

void CEncoder::NewFrameReady() {
    m_encodeFinished.Reset();
    m_newFrameReady.Set();
}

void CEncoder::WaitForEncode() { m_encodeFinished.Wait(); }

void CEncoder::OnStreamStart() { m_scheduler.OnStreamStart(); }

void CEncoder::InsertIDR() { m_scheduler.InsertIDR(); }

void CEncoder::CaptureFrame() { }
