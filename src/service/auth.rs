use crate::{
    error::AuthError,
    infrastructure::SupabaseClient,
    models::{AuthIdentity, AuthSession, Session, User},
};

#[derive(Clone)]
pub(crate) struct AuthService {
    supabase: SupabaseClient,
}

impl AuthService {
    pub fn new(supabase: SupabaseClient) -> Self {
        Self { supabase }
    }

    pub async fn login(&self, email: &str, password: &str) -> Result<Session, AuthError> {
        let email = email.trim();
        if email.len() > 254 || !email.contains('@') || password.is_empty() || password.len() > 1024
        {
            return Err(AuthError::InvalidInput);
        }
        self.session(self.supabase.login(email, password).await?)
            .await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<Session, AuthError> {
        if refresh_token.is_empty() || refresh_token.len() > 4096 {
            return Err(AuthError::Unauthorized);
        }
        self.session(self.supabase.refresh(refresh_token).await?)
            .await
    }

    pub async fn me(&self, token: &str) -> Result<User, AuthError> {
        let identity = self.supabase.verified_user(token).await?;
        self.profile(identity, token).await
    }

    pub async fn logout(&self, token: &str) -> Result<(), AuthError> {
        self.supabase.logout(token).await
    }

    async fn profile(&self, identity: AuthIdentity, token: &str) -> Result<User, AuthError> {
        if identity.role.as_deref() != Some("authenticated") || identity.email.is_none() {
            return Err(AuthError::Unauthorized);
        }
        self.supabase
            .profiles(identity.id, token)
            .await?
            .into_iter()
            .find(|profile| profile.id == identity.id)
            .ok_or(AuthError::ProfileMissing)
    }

    async fn session(&self, session: AuthSession) -> Result<Session, AuthError> {
        if session.token_type != "bearer"
            || session.access_token.is_empty()
            || session.refresh_token.is_empty()
            || session.expires_in == 0
            || session.expires_in > 604800
        {
            return Err(AuthError::Unavailable);
        }
        let user = self.profile(session.user, &session.access_token).await?;
        Ok(Session {
            access_token: session.access_token,
            refresh_token: session.refresh_token,
            expires_in: session.expires_in,
            token_type: "bearer",
            user,
        })
    }
}
