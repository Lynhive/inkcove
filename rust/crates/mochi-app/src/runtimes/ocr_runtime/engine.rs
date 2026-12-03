//! OCR objects retain their apartment; application runtime owners retain MTA factories.
use mochi_platform::com::ComGuard;
use windows::core::{Result, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::SoftwareBitmap;
use windows::Media::Ocr::{OcrEngine, OcrResult};

pub struct Engine {
    inner: OcrEngine,
    _com: ComGuard,
}

impl Engine {
    pub(super) fn create() -> anyhow::Result<Self> {
        let com = ComGuard::winrt_current_or_mta()?;
        #[cfg(test)]
        crate::test_support::keep_winrt_runtime();
        let inner = create_inner()?;
        Ok(Self { inner, _com: com })
    }

    pub(super) fn max_image_dimension(&self) -> Result<u32> {
        OcrEngine::MaxImageDimension()
    }

    pub(super) fn recognize(&self, bitmap: &SoftwareBitmap) -> Result<OcrResult> {
        self.inner.RecognizeAsync(bitmap)?.join()
    }
}

fn create_inner() -> anyhow::Result<OcrEngine> {
    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }
    for tag in ["zh-Hans-CN", "zh-Hans", "en-US"] {
        if let Ok(language) = Language::CreateLanguage(&HSTRING::from(tag)) {
            if OcrEngine::IsLanguageSupported(&language).unwrap_or(false) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language) {
                    return Ok(engine);
                }
            }
        }
    }
    if let Ok(languages) = OcrEngine::AvailableRecognizerLanguages() {
        if languages.Size().unwrap_or(0) > 0 {
            if let Ok(first) = languages.GetAt(0) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&first) {
                    return Ok(engine);
                }
            }
        }
    }
    anyhow::bail!(mochi_i18n::pick(
        "当前 Windows 系统未安装可用的 Windows.Media.Ocr 识别语言包",
        "No Windows.Media.Ocr language pack is installed on this Windows system",
    ))
}

#[cfg(test)]
pub fn is_language_supported(language: &Language) -> Result<bool> {
    let _com = ComGuard::winrt_current_or_mta()?;
    crate::test_support::keep_winrt_runtime();
    OcrEngine::IsLanguageSupported(language)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_factories_survive_consecutive_worker_apartment_shutdowns() {
        for _ in 0..3 {
            std::thread::spawn(|| {
                let com = ComGuard::winrt_current_or_mta().unwrap();
                crate::test_support::keep_winrt_runtime();
                assert!(OcrEngine::MaxImageDimension().unwrap() > 0);
                let engine = Engine::create().ok();
                drop(engine);
                drop(com);
                // The engine releases its explicit apartment; the harness runtime remains.
                let _sta = ComGuard::sta().unwrap();
            })
            .join()
            .unwrap();
        }
    }

    #[test]
    fn winrt_stream_factories_survive_consecutive_worker_apartments() {
        for _ in 0..3 {
            std::thread::spawn(|| {
                let _com = ComGuard::winrt_current_or_mta().unwrap();
                crate::test_support::keep_winrt_runtime();
                let stream = windows::Storage::Streams::InMemoryRandomAccessStream::new().unwrap();
                let output = stream.GetOutputStreamAt(0).unwrap();
                let writer =
                    windows::Storage::Streams::DataWriter::CreateDataWriter(&output).unwrap();
                writer.WriteBytes(b"ocr worker").unwrap();
                writer.StoreAsync().unwrap().join().unwrap();
            })
            .join()
            .unwrap();
        }
    }
}
