//! YAML text read into the project's types.

use crate::glsl::parse::Result;
use serde::de::DeserializeOwned;

/// A YAML text as a `T`; untyped values are held as JSON's. Only YAML 1.2's own spellings are numbers
/// and booleans: `yes`, `1_000`, `007` and `0XFF` are strings. A key twice is an error.
pub fn from_yaml<T: DeserializeOwned>(text: &str) -> Result<T> {
    let options = serde_saphyr::options! {
        strict_booleans: true,
        allow_numeric_underscores: false,
        leading_zero_numbers_as_strings: true,
        lowercase_radix_prefixes_only: true,
        merge_keys: serde_saphyr::MergeKeyPolicy::AsOrdinary,
        with_snippet: false,
    };
    serde_saphyr::from_str_with_options(text, options)
        .map_err(|e| e.to_string().replace(", set DuplicateKeyPolicy in Options if acceptable", ""))
}
