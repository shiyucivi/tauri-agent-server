/// Failures shared by the service and infrastructure layers, independent of HTTP.
pub(crate) enum AuthError {
    Unauthorized,
    Unavailable,
    InvalidInput,
    InvalidCredentials,
    ProfileMissing,
    UpstreamRateLimited,
    LocalRateLimited,
}

#[derive(Debug)]
pub(crate) enum ModelConfigError {
    InvalidInput,
    NotFound,
    Unavailable,
    DecryptionFailed,
    Unauthorized,
    RateLimited,
}
