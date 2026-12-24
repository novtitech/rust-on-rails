//! O tipo de um arquivo pelos primeiros bytes (*magic bytes*, ADR 0456).

/// O tipo de um arquivo reconhecido pelo conteúdo, não pelo nome nem pelo `Content-Type` que o
/// cliente declara.
///
/// Só tipos binários com assinatura fixa no começo. Texto (SVG, HTML, CSV) não tem assinatura
/// confiável e nunca é reconhecido: com [`Storage::put_upload_as`](crate::Storage::put_upload_as),
/// ele é recusado. Os formatos do Office (`docx`, `xlsx`) são ZIP por dentro e aparecem como
/// [`FileKind::Zip`].
///
/// ```
/// use rors_storage::FileKind;
///
/// assert_eq!(FileKind::detect(b"%PDF-1.7\n..."), Some(FileKind::Pdf));
/// assert_eq!(FileKind::detect(b"<svg xmlns=..."), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum FileKind {
    /// `%PDF-`.
    Pdf,
    /// `89 50 4E 47 0D 0A 1A 0A`.
    Png,
    /// `FF D8 FF`.
    Jpeg,
    /// `GIF87a` ou `GIF89a`.
    Gif,
    /// `RIFF`, quatro bytes de tamanho e `WEBP`.
    Webp,
    /// `PK 03 04`, ou `PK 05 06` no ZIP vazio.
    Zip,
}

impl FileKind {
    /// Quantos bytes do começo bastam para reconhecer qualquer tipo.
    pub const SIGNATURE_BYTES: usize = 12;

    /// Todos os tipos reconhecidos.
    pub const ALL: &'static [FileKind] = &[Self::Pdf, Self::Png, Self::Jpeg, Self::Gif, Self::Webp, Self::Zip];

    /// O tipo pelos primeiros bytes de `head`, ou `None` se nenhuma assinatura conhecida bate
    /// (inclusive com menos bytes que a assinatura).
    #[must_use]
    pub fn detect(head: &[u8]) -> Option<Self> {
        let starts = |signature: &[u8]| head.starts_with(signature);
        if starts(b"%PDF-") {
            Some(Self::Pdf)
        } else if starts(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if starts(b"\xff\xd8\xff") {
            Some(Self::Jpeg)
        } else if starts(b"GIF87a") || starts(b"GIF89a") {
            Some(Self::Gif)
        } else if starts(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()) {
            Some(Self::Webp)
        } else if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") {
            Some(Self::Zip)
        } else {
            None
        }
    }

    /// O tipo de mídia (`application/pdf`).
    #[must_use]
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Zip => "application/zip",
        }
    }

    /// A extensão da chave, sem o ponto (`pdf`).
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Zip => "zip",
        }
    }

    /// O tipo de uma extensão de arquivo, sem o ponto e sem diferença entre maiúsculas e
    /// minúsculas (`PDF`, `jpeg` e `jpg`), ou `None` se não é de um tipo reconhecido.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let known = [("jpeg", Self::Jpeg)];
        Self::ALL
            .iter()
            .map(|kind| (kind.extension(), *kind))
            .chain(known)
            .find(|(name, _)| name.eq_ignore_ascii_case(extension))
            .map(|(_, kind)| kind)
    }

    /// O nome para mostrar numa mensagem (`PDF`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Webp => "WebP",
            Self::Zip => "ZIP",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FileKind;

    #[test]
    fn each_signature_is_recognized_from_its_first_bytes() {
        let cases: [(&[u8], FileKind); 8] = [
            (b"%PDF-1.4\n%\xe2\xe3", FileKind::Pdf),
            (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", FileKind::Png),
            (b"\xff\xd8\xff\xe0\0\x10JFIF", FileKind::Jpeg),
            (b"GIF87a\x01\0", FileKind::Gif),
            (b"GIF89a\x01\0", FileKind::Gif),
            (b"RIFF\x24\0\0\0WEBPVP8 ", FileKind::Webp),
            (b"PK\x03\x04\x14\0\0\0", FileKind::Zip),
            (b"PK\x05\x06\0\0\0\0", FileKind::Zip),
        ];
        for (head, kind) in cases {
            assert_eq!(FileKind::detect(head), Some(kind), "{head:?}");
            assert!(head.len() <= 16 && FileKind::ALL.contains(&kind));
        }
    }

    #[test]
    fn text_truncated_and_look_alike_heads_are_not_recognized() {
        let heads: [&[u8]; 11] = [
            b"",
            b"%PDF",
            b"\x89PNG\r\n",
            b"\xff\xd8",
            b"GIF88a",
            b"RIFF\x24\0\0\0WAVEfmt ",
            b"RIFF\x24\0\0\0WEB",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\">",
            b"<!DOCTYPE html><html>",
            b" %PDF-1.4",
            b"PK\x01\x02",
        ];
        for head in heads {
            assert_eq!(FileKind::detect(head), None, "{head:?}");
        }
    }

    #[test]
    fn extensions_name_their_kind_ignoring_case() {
        for kind in FileKind::ALL {
            assert_eq!(FileKind::from_extension(kind.extension()), Some(*kind));
            assert_eq!(FileKind::from_extension(&kind.extension().to_uppercase()), Some(*kind));
        }
        assert_eq!(FileKind::from_extension("JPEG"), Some(FileKind::Jpeg));
        for other in ["", "svg", "html", "pdf.exe", "jpe", ".pdf"] {
            assert_eq!(FileKind::from_extension(other), None, "{other}");
        }
    }

    #[test]
    fn the_signature_fits_in_signature_bytes_and_names_are_consistent() {
        // WebP é a assinatura mais longa: `WEBP` termina no byte 12.
        assert_eq!(FileKind::detect(&b"RIFF\0\0\0\0WEBP"[..FileKind::SIGNATURE_BYTES]), Some(FileKind::Webp));
        for kind in FileKind::ALL {
            assert!(kind.media_type().contains('/'));
            assert!(!kind.extension().is_empty() && kind.extension().bytes().all(|b| b.is_ascii_lowercase()));
            let json = serde_json::to_string(kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.extension().replace("jpg", "jpeg")));
        }
    }
}
