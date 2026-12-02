//! The QR matrix the desktop draws for a pairing link.
//!
//! `qrcodegen` builds the matrix; this module keeps the encoder's answer independent of the UI
//! toolkit, so the app can paint modules with its own shapes and the crate can test the encoding
//! without a window. [`QrMatrix`] holds no text and [`QrError`] carries none: the encoded string
//! is a credential, so neither value can print it.

use std::fmt;

use qrcodegen::{QrCode, QrCodeEcc};

/// Why a QR matrix could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrError {
    /// The text is empty, so there is nothing to encode.
    Empty,
    /// The text does not fit the largest version at the medium error correction level.
    TooLong,
}

impl fmt::Display for QrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the pairing code has no data"),
            Self::TooLong => f.write_str("the pairing code data is too long"),
        }
    }
}

impl std::error::Error for QrError {}

/// One square QR matrix: `size * size` modules, row by row, dark or light.
///
/// The matrix includes the quiet zone in neither direction: `get` answers only inside
/// [`QrMatrix::size`], and the caller adds the white border the standard asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrMatrix {
    size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    /// Encodes `text` at the medium error correction level.
    pub fn encode(text: &str) -> Result<Self, QrError> {
        if text.is_empty() {
            return Err(QrError::Empty);
        }
        let code = QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|_| QrError::TooLong)?;
        let size = usize::try_from(code.size()).map_err(|_| QrError::TooLong)?;
        let mut modules = Vec::with_capacity(size * size);
        for y in 0..size {
            for x in 0..size {
                modules.push(code.get_module(x as i32, y as i32));
            }
        }
        Ok(Self { size, modules })
    }

    /// The number of modules on one side.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Whether the module at `x`, `y` is dark. Coordinates outside the matrix are light.
    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.modules[y * self.size + x]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finder pattern is a dark 7x7 ring, a light ring, and a dark 3x3 core.
    fn finder(matrix: &QrMatrix, left: usize, top: usize) -> bool {
        matrix.get(left, top)
            && matrix.get(left + 6, top)
            && matrix.get(left, top + 6)
            && matrix.get(left + 6, top + 6)
            && !matrix.get(left + 1, top + 1)
            && !matrix.get(left + 5, top + 5)
            && matrix.get(left + 2, top + 2)
            && matrix.get(left + 4, top + 4)
    }

    #[test]
    fn a_pairing_link_becomes_a_square_matrix_with_three_finders() {
        let matrix =
            QrMatrix::encode("https://margen.app/#token=ghp_value&repo=margen%2Fvault&branch=main")
                .expect("a link encodes");
        let size = matrix.size();
        assert!(size >= 21, "{size}");
        assert!(
            finder(&matrix, 0, 0),
            "the top-left finder is dark and ringed"
        );
        assert!(finder(&matrix, size - 7, 0), "the top-right finder");
        assert!(finder(&matrix, 0, size - 7), "the bottom-left finder");
        assert!(
            !matrix.get(7, 0) && !matrix.get(0, 7),
            "the finders are separated from the data by a light ring"
        );
        assert!(!matrix.get(size, 0), "outside the matrix is light");
        assert!(!matrix.get(0, size));
        assert!(!matrix.get(size, size));
    }

    #[test]
    fn the_matrix_grows_with_the_text_and_stays_square() {
        let small = QrMatrix::encode("https://margen.app/").expect("a short link encodes");
        let long = QrMatrix::encode(&format!("https://margen.app/#token={}", "a".repeat(600)))
            .expect("a long link encodes");
        assert!(
            long.size() > small.size(),
            "{} {}",
            small.size(),
            long.size()
        );
    }

    #[test]
    fn empty_and_too_long_text_is_rejected_without_echoing_it() {
        assert_eq!(QrMatrix::encode(""), Err(QrError::Empty));
        let long = "secret".repeat(1000);
        assert_eq!(QrMatrix::encode(&long), Err(QrError::TooLong));
        for error in [QrError::Empty, QrError::TooLong] {
            let text = format!("{error} {error:?}");
            assert!(!text.contains("secret"), "{text}");
        }
    }
}
