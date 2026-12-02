//! Bots you manage: `/api/v1/bots/*`, `/api/v1/bot-offers/*` and the server
//! owners' `/api/v1/administration/bots`.
//!
//! A bot is an ordinary account that one other account manages. The owner
//! changes its profile, password and owner from their own sign-in; the three
//! actions that could take the bot away ask for the owner's own proof.

use std::time::Duration;

use ircord_contract as c;

use super::auth::Proof;
use super::uploads::{FileData, Progress, UploadError};
use super::{Api, ApiError, Method, segment};

/// `/api/v1/bots/{bot}`.
fn path(bot: &str) -> String {
    format!("/api/v1/bots/{}", segment(bot))
}

impl Api {
    /// `GET /api/v1/bots`: the bots this account manages.
    pub async fn bots(&self) -> Result<Vec<c::BotAccount>, ApiError> {
        let list: c::ItemsBotAccount = self.get("/api/v1/bots").await?;
        Ok(list.items)
    }

    /// `POST /api/v1/bots`: manage a bot, shown by its current password. 403:
    /// the password is wrong, or no account exists and this one may not
    /// create it; 409: the bot has an owner already.
    pub async fn link_bot(
        &self,
        username: &str,
        password: &str,
    ) -> Result<c::BotAccount, ApiError> {
        let body = c::BotLink {
            username: username.to_string(),
            password: password.to_string(),
        };
        self.call(Method::POST, "/api/v1/bots", &body).await
    }

    /// `GET /api/v1/bots/{bot}/profile`: the bot's profile.
    pub async fn bot_profile(&self, bot: &str) -> Result<c::Member, ApiError> {
        self.get(&format!("{}/profile", path(bot))).await
    }

    /// `PATCH /api/v1/bots/{bot}/profile`: change the bot's profile.
    pub async fn update_bot_profile(
        &self,
        bot: &str,
        update: &c::ProfileUpdate,
    ) -> Result<c::Member, ApiError> {
        self.call(Method::PATCH, &format!("{}/profile", path(bot)), update)
            .await
    }

    /// `POST /api/v1/bots/{bot}/password`: give the bot a new password. Needs
    /// your own password or passkey confirmation; 403 means it is wrong.
    pub async fn set_bot_password(
        &self,
        bot: &str,
        proof: Proof<'_>,
        password: &str,
    ) -> Result<c::PasswordResetResult, ApiError> {
        let (current, confirmation) = proof.split();
        let body = c::BotPasswordChange {
            current,
            confirmation,
            password: password.to_string(),
        };
        self.call(Method::POST, &format!("{}/password", path(bot)), &body)
            .await
    }

    /// `GET /api/v1/bots/{bot}/activity`: who changed what, newest first.
    pub async fn bot_activity(&self, bot: &str) -> Result<Vec<c::OwnerEvent>, ApiError> {
        let list: c::ItemsOwnerEvent = self.get(&format!("{}/activity", path(bot))).await?;
        Ok(list.items)
    }

    /// `POST /api/v1/bots/{bot}/handover`: offer the bot to the account named
    /// `username`, who has to accept. Needs your own proof.
    pub async fn offer_bot(
        &self,
        bot: &str,
        proof: Proof<'_>,
        username: &str,
    ) -> Result<c::BotAccount, ApiError> {
        let (current, confirmation) = proof.split();
        let body = c::BotHandover {
            username: username.to_string(),
            current,
            confirmation,
        };
        self.call(Method::POST, &format!("{}/handover", path(bot)), &body)
            .await
    }

    /// `DELETE /api/v1/bots/{bot}/handover`: withdraw the offer.
    pub async fn cancel_bot_offer(&self, bot: &str) -> Result<(), ApiError> {
        self.delete(&format!("{}/handover", path(bot))).await
    }

    /// `DELETE /api/v1/bots/{bot}/owner`: stop managing the bot. It stays a
    /// normal account.
    pub async fn release_bot(&self, bot: &str) -> Result<(), ApiError> {
        self.delete(&format!("{}/owner", path(bot))).await
    }

    /// `DELETE /api/v1/bots/{bot}`: delete the bot's account for good. Needs
    /// your own proof. Your session stays.
    pub async fn delete_bot(&self, bot: &str, proof: Proof<'_>) -> Result<(), ApiError> {
        let (password, confirmation) = proof.split();
        let body = c::BotDeletion {
            password,
            confirmation,
        };
        self.call_empty(Method::DELETE, &path(bot), &body).await
    }

    /// `GET /api/v1/bot-offers`: bots other accounts offered to this one.
    pub async fn bot_offers(&self) -> Result<Vec<c::BotOfferView>, ApiError> {
        let list: c::ItemsBotOfferView = self.get("/api/v1/bot-offers").await?;
        Ok(list.items)
    }

    /// `POST /api/v1/bot-offers/{bot}/accept`: manage the bot offered to you.
    pub async fn accept_bot_offer(&self, bot: &str) -> Result<c::BotAccount, ApiError> {
        let path = format!("/api/v1/bot-offers/{}/accept", segment(bot));
        self.call(Method::POST, &path, &serde_json::json!({})).await
    }

    /// `DELETE /api/v1/bot-offers/{bot}`: decline the bot offered to you.
    pub async fn decline_bot_offer(&self, bot: &str) -> Result<(), ApiError> {
        self.delete(&format!("/api/v1/bot-offers/{}", segment(bot)))
            .await
    }

    /// `POST /api/v1/bots/{bot}/uploads?networkId=`: upload a picture the bot
    /// owns. See [`Api::upload_file`].
    pub async fn upload_bot_file(
        &self,
        bot: &str,
        network: &str,
        file: &FileData,
        progress: &Progress,
        stall: Duration,
    ) -> Result<c::Upload, UploadError> {
        self.upload_to(
            &format!("{}/uploads", path(bot)),
            &[("networkId", network)],
            file,
            progress,
            stall,
        )
        .await
    }

    /// `GET /api/v1/administration/bots`: every managed bot, for server owners.
    pub async fn administration_bots(&self) -> Result<Vec<c::BotAccount>, ApiError> {
        let list: c::ItemsBotAccount = self.get("/api/v1/administration/bots").await?;
        Ok(list.items)
    }

    /// `POST /api/v1/administration/bots`: make the account named `owner`
    /// the owner of the bot named `bot`, without the bot's password. 409: the
    /// bot's account is in use, or a rule forbids the link.
    pub async fn administration_assign_bot_owner(
        &self,
        bot: &str,
        owner: &str,
        reason: Option<String>,
    ) -> Result<c::BotAccount, ApiError> {
        let body = c::BotAssignment {
            bot: bot.to_string(),
            owner: owner.to_string(),
            reason: reason.filter(|r| !r.trim().is_empty()),
        };
        self.call(Method::POST, "/api/v1/administration/bots", &body)
            .await
    }

    /// `DELETE /api/v1/administration/bots/{bot}/owner`: the bot has no owner
    /// afterwards and is a normal account.
    pub async fn administration_remove_bot_owner(
        &self,
        bot: &str,
        reason: Option<String>,
    ) -> Result<(), ApiError> {
        let path = format!("/api/v1/administration/bots/{}/owner", segment(bot));
        let mut request = self.request(Method::DELETE, &path);
        if let Some(reason) = reason.filter(|r| !r.trim().is_empty()) {
            request = request.query(&[("reason", reason)]);
        }
        self.send(request).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::client::runtime;
    use crate::testing::{CannedServer, Reply};

    const WAIT: Duration = Duration::from_secs(5);

    fn bot(id: &str, name: &str) -> serde_json::Value {
        json!({
            "id": id, "username": name, "createdAt": "2026-11-01T00:00:00Z", "sessions": 0,
            "networkId": "n1", "status": "connected",
            "owner": {"id": "a1", "username": "me", "source": "password",
                      "grantedAt": "2026-11-01T00:00:00Z"}
        })
    }

    #[test]
    fn bots_are_listed_linked_and_released() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route(
            "GET",
            "/api/v1/bots",
            200,
            json!({"items": [bot("b1", "robo")]}),
        );
        server.route("POST", "/api/v1/bots", 200, bot("b2", "maia"));
        server.route_reply("DELETE", "/api/v1/bots/*/owner", Reply::empty());
        let api = server.api();

        let list = rt.block_on(api.bots()).unwrap();
        assert_eq!(list[0].username, "robo");
        assert_eq!(list[0].owner.source, c::BotOwnerSource::Password);
        assert_eq!(list[0].network_id.as_deref(), Some("n1"));

        let linked = rt.block_on(api.link_bot("robo", "pw")).unwrap();
        assert_eq!(linked.id, "b2");
        let sent = server.wait_for("POST", "/api/v1/bots", WAIT);
        assert_eq!(sent.json(), json!({"username": "robo", "password": "pw"}));

        rt.block_on(api.release_bot("b/1")).unwrap();
        let sent = server.wait_for("DELETE", "/api/v1/bots/*/owner", WAIT);
        assert_eq!(sent.path, "/api/v1/bots/b%2F1/owner");
    }

    #[test]
    fn a_bot_profile_is_read_and_changed() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let member =
            json!({"id": "n1:robo", "networkId": "n1", "nick": "robo", "displayName": "Robo"});
        server.route("GET", "/api/v1/bots/b1/profile", 200, member.clone());
        server.route("PATCH", "/api/v1/bots/b1/profile", 200, member);
        server.route(
            "GET",
            "/api/v1/bots/b1/activity",
            200,
            json!({"items": [{"actor": "me", "action": "bot-link", "target": "robo",
                              "outcome": "linked", "at": "2026-11-02T00:00:00Z"}]}),
        );
        let api = server.api();

        assert_eq!(rt.block_on(api.bot_profile("b1")).unwrap().nick, "robo");
        let update = c::ProfileUpdate {
            display_name: Some("Robo".into()),
            ..Default::default()
        };
        rt.block_on(api.update_bot_profile("b1", &update)).unwrap();
        let sent = server.wait_for("PATCH", "/api/v1/bots/b1/profile", WAIT);
        assert_eq!(sent.json(), json!({"displayName": "Robo"}));
        let events = rt.block_on(api.bot_activity("b1")).unwrap();
        assert_eq!(events[0].action, "bot-link");
    }

    #[test]
    fn protected_calls_carry_the_proof() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route(
            "POST",
            "/api/v1/bots/b1/password",
            200,
            json!({"status": "completed"}),
        );
        server.route("POST", "/api/v1/bots/b1/handover", 200, bot("b1", "robo"));
        server.route_reply("DELETE", "/api/v1/bots/b1", Reply::empty());
        let api = server.api();

        let done = rt
            .block_on(api.set_bot_password("b1", Proof::Password("mine"), "new"))
            .unwrap();
        assert_eq!(done.status, c::PasswordResetResultStatus::Completed);
        rt.block_on(api.set_bot_password("b1", Proof::Passkey("c1"), "new"))
            .unwrap();
        let sent = server.requests_to("POST", "/api/v1/bots/b1/password");
        assert_eq!(
            sent[0].json(),
            json!({"current": "mine", "password": "new"})
        );
        assert_eq!(
            sent[1].json(),
            json!({"confirmation": "c1", "password": "new"})
        );

        rt.block_on(api.offer_bot("b1", Proof::Password("mine"), "bob"))
            .unwrap();
        let sent = server.wait_for("POST", "/api/v1/bots/b1/handover", WAIT);
        assert_eq!(sent.json(), json!({"username": "bob", "current": "mine"}));

        rt.block_on(api.delete_bot("b1", Proof::Passkey("c2")))
            .unwrap();
        let sent = server.wait_for("DELETE", "/api/v1/bots/b1", WAIT);
        assert_eq!(sent.json(), json!({"confirmation": "c2"}));
    }

    #[test]
    fn a_refused_proof_is_not_a_sign_out() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route_reply(
            "POST",
            "/api/v1/bots/b1/password",
            Reply::problem(403, "That password is not right."),
        );
        let api = server.api();
        let error = rt
            .block_on(api.set_bot_password("b1", Proof::Password("wrong"), "new"))
            .unwrap_err();
        assert!(
            matches!(error, ApiError::Http { status: 403, .. }),
            "{error:?}"
        );
        assert_eq!(error.to_string(), "That password is not right.");
        assert!(api.cookie().is_some(), "a refused proof keeps the session");
    }

    #[test]
    fn offers_are_listed_accepted_and_declined() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route(
            "GET",
            "/api/v1/bot-offers",
            200,
            json!({"items": [{"botId": "b2", "username": "maia", "from": "zed",
                              "offeredAt": "2026-11-01T00:00:00Z",
                              "expiresAt": "2026-11-08T00:00:00Z"}]}),
        );
        server.route(
            "POST",
            "/api/v1/bot-offers/*/accept",
            200,
            bot("b2", "maia"),
        );
        server.route_reply("DELETE", "/api/v1/bot-offers/*", Reply::empty());
        server.route_reply("DELETE", "/api/v1/bots/b1/handover", Reply::empty());
        let api = server.api();

        let offers = rt.block_on(api.bot_offers()).unwrap();
        assert_eq!(
            (offers[0].bot_id.as_str(), offers[0].from.as_str()),
            ("b2", "zed")
        );
        rt.block_on(api.accept_bot_offer("b2")).unwrap();
        server.wait_for("POST", "/api/v1/bot-offers/b2/accept", WAIT);
        rt.block_on(api.decline_bot_offer("b3")).unwrap();
        server.wait_for("DELETE", "/api/v1/bot-offers/b3", WAIT);
        rt.block_on(api.cancel_bot_offer("b1")).unwrap();
        server.wait_for("DELETE", "/api/v1/bots/b1/handover", WAIT);
    }

    #[test]
    fn a_bot_file_goes_to_the_bots_route() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        let upload = json!({"id": "u1", "url": "/files/u1", "name": "a.png",
                            "contentType": "image/png", "size": 3});
        server.route("POST", "/api/v1/bots/b1/uploads", 200, upload.clone());
        server.route("POST", "/api/v1/uploads", 200, upload);
        let api = server.api();
        let file = FileData::new("a.png", "image/png", vec![1, 2, 3]);
        let progress = Progress::default();

        rt.block_on(api.upload_bot_file("b1", "n1", &file, &progress, Duration::from_secs(5)))
            .unwrap();
        let sent = server.wait_for("POST", "/api/v1/bots/b1/uploads", WAIT);
        assert_eq!(sent.query_param("networkId").as_deref(), Some("n1"));
        assert_eq!(sent.query_param("use"), None);
        assert!(
            sent.body.windows(3).any(|w| w == [1, 2, 3]),
            "the file is in the multipart body"
        );

        rt.block_on(api.upload_file(
            "n1",
            super::super::uploads::UploadUse::Other,
            &file,
            &progress,
            Duration::from_secs(5),
        ))
        .unwrap();
        server.wait_for("POST", "/api/v1/uploads", WAIT);
    }

    #[test]
    fn server_owners_list_assign_and_remove() {
        let rt = runtime().unwrap();
        let server = CannedServer::start(&rt);
        server.route(
            "GET",
            "/api/v1/administration/bots",
            200,
            json!({"items": [bot("b1", "robo")]}),
        );
        server.route(
            "POST",
            "/api/v1/administration/bots",
            200,
            bot("b1", "robo"),
        );
        server.route_reply(
            "DELETE",
            "/api/v1/administration/bots/*/owner",
            Reply::empty(),
        );
        let api = server.api();

        assert_eq!(rt.block_on(api.administration_bots()).unwrap().len(), 1);
        rt.block_on(api.administration_assign_bot_owner("robo", "bob", Some("asked".into())))
            .unwrap();
        let sent = server.wait_for("POST", "/api/v1/administration/bots", WAIT);
        assert_eq!(
            sent.json(),
            json!({"bot": "robo", "owner": "bob", "reason": "asked"})
        );
        rt.block_on(api.administration_assign_bot_owner("robo", "eve", Some("  ".into())))
            .unwrap();
        let sent = server.wait_for_nth("POST", "/api/v1/administration/bots", 2, WAIT);
        assert_eq!(sent.json(), json!({"bot": "robo", "owner": "eve"}));

        rt.block_on(api.administration_remove_bot_owner("b1", Some("left".into())))
            .unwrap();
        let sent = server.wait_for("DELETE", "/api/v1/administration/bots/*/owner", WAIT);
        assert_eq!(sent.path, "/api/v1/administration/bots/b1/owner");
        assert_eq!(sent.query_param("reason").as_deref(), Some("left"));
        rt.block_on(api.administration_remove_bot_owner("b2", None))
            .unwrap();
        let sent = server.wait_for_nth("DELETE", "/api/v1/administration/bots/*/owner", 2, WAIT);
        assert_eq!(sent.query_param("reason"), None);
    }
}
