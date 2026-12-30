//! One portable grammar for disk paths, VM requests and embedded specifiers.
use crate::JsError;

pub(crate) fn local(name: &str) -> bool {
    name.len() <= 512
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.ends_with('.')
                && part.len() <= 128
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

pub(crate) fn virtual_name(name: &str) -> bool {
    matches!(name.split_once(':'), Some(("pipit" | "mod", path)) if local(path))
}

pub(crate) fn resolve(from: &str, request: &str) -> Result<String, JsError> {
    if virtual_name(request) {
        return Ok(request.into());
    }
    if let Some(relative) = request.strip_prefix("./")
        && local(relative)
    {
        let name = if let Some((dir, _)) = from.rsplit_once('/') {
            format!("{dir}/{relative}")
        } else if let Some((scheme, _)) = from.split_once(':') {
            format!("{scheme}:{relative}")
        } else {
            relative.into()
        };
        if local(&name) || virtual_name(&name) {
            return Ok(name);
        }
    }
    Err(JsError::ForbiddenImport(format!("{from}: {request}")))
}
