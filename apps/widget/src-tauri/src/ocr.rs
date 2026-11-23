use crate::logging::log_message;

/// Run Apple Vision OCR on an image file. Returns the recognized text joined by
/// newlines (Vision's natural top-down, left-to-right order).
///
/// Returns `Ok(None)` when the file doesn't exist — the caller treats it as a
/// non-fatal "no OCR" case.
#[cfg(target_os = "macos")]
pub fn ocr_image(path: &str) -> Result<Option<String>, String> {
    use apple_vision::recognize_text::{RecognitionLevel, TextRecognizer};

    if !std::path::Path::new(path).exists() {
        return Ok(None);
    }

    let recognizer = TextRecognizer::new()
        .with_recognition_level(RecognitionLevel::Accurate)
        .with_language_correction(true);

    let observations = recognizer
        .recognize_in_path(path)
        .map_err(|e| format!("OCR failed: {}", e))?;

    if observations.is_empty() {
        return Ok(None);
    }

    let text = observations
        .iter()
        .map(|obs| obs.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    log_message(&format!(
        "[scribe] OCR extracted {} chars from {:?}",
        text.len(),
        path
    ));
    Ok(Some(text))
}

#[cfg(target_os = "windows")]
pub fn ocr_image(path: &str) -> Result<Option<String>, String> {
    windows::ocr(path)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn ocr_image(path: &str) -> Result<Option<String>, String> {
    let _ = path;
    Ok(None)
}

#[cfg(target_os = "windows")]
mod windows {
    use super::log_message;
    use windows::core::{Error, HSTRING};
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::{FileAccessMode, StorageFile};

    fn ocr_error(error: Error) -> String {
        format!("OCR failed: {}", error)
    }

    pub fn ocr(path: &str) -> Result<Option<String>, String> {
        if !std::path::Path::new(path).exists() {
            return Ok(None);
        }

        let wide_path = HSTRING::from(path);
        let file = StorageFile::GetFileFromPathAsync(&wide_path)
            .map_err(ocr_error)?
            .get()
            .map_err(ocr_error)?;
        let stream = file
            .OpenAsync(FileAccessMode::Read)
            .map_err(ocr_error)?
            .get()
            .map_err(ocr_error)?;
        let decoder = BitmapDecoder::CreateAsync(&stream)
            .map_err(ocr_error)?
            .get()
            .map_err(ocr_error)?;
        let bitmap = decoder
            .GetSoftwareBitmapAsync()
            .map_err(ocr_error)?
            .get()
            .map_err(ocr_error)?;

        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(ocr_error)?;
        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(ocr_error)?
            .get()
            .map_err(ocr_error)?;

        let lines = result.Lines().map_err(ocr_error)?;
        let count = lines.Size().map_err(ocr_error)?;
        let mut parts = Vec::with_capacity(count as usize);
        for index in 0..count {
            let line = lines.GetAt(index).map_err(ocr_error)?;
            parts.push(line.Text().map_err(ocr_error)?.to_string());
        }

        let text = parts.join("\n");
        if text.trim().is_empty() {
            return Ok(None);
        }
        log_message(&format!(
            "[scribe] OCR extracted {} chars from {:?}",
            text.len(),
            path
        ));
        Ok(Some(text))
    }
}
