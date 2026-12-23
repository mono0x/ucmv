use unicode_normalization::{UnicodeNormalization, is_nfc, is_nfd};

#[derive(Copy, Clone, Debug)]
pub enum Form {
    Nfc,
    Nfd,
}

/// Returns `None` if `name` is already in `form`.
pub fn convert(name: &str, form: Form) -> Option<String> {
    match form {
        Form::Nfc => (!is_nfc(name)).then(|| name.nfc().collect()),
        Form::Nfd => (!is_nfd(name)).then(|| name.nfd().collect()),
    }
}
