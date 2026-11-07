#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Jpeg,
    Png,
}

impl MediaType {
    /// Recognises an image by its leading magic bytes.
    pub fn of_image(image: &[u8]) -> Option<Self> {
        if image.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if image.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else {
            None
        }
    }

    pub fn as_mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }

    pub fn file_extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    pub fn from_mime(mime: &str) -> Option<Self> {
        match mime {
            "image/jpeg" => Some(Self::Jpeg),
            "image/png" => Some(Self::Png),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jpeg_and_a_png_are_recognised_by_their_magic_bytes() {
        assert_eq!(
            MediaType::of_image(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(MediaType::Jpeg)
        );
        assert_eq!(
            MediaType::of_image(b"\x89PNG\r\n\x1a\n\0\0"),
            Some(MediaType::Png)
        );
    }

    #[test]
    fn bytes_of_another_format_are_not_an_image() {
        assert_eq!(MediaType::of_image(b"GIF89a"), None);
    }

    #[test]
    fn a_media_type_survives_its_mime_round_trip() {
        for media_type in [MediaType::Jpeg, MediaType::Png] {
            assert_eq!(MediaType::from_mime(media_type.as_mime()), Some(media_type));
        }
    }
}
