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
