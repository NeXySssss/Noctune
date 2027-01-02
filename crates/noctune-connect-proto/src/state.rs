use serde::{Deserialize, Serialize};

use crate::crypto::{PubKey32, RoomId, Sig64, room_assignment_digest, schnorr_verify_digest};
use crate::url::normalize_relay_http_url;
use crate::{ProtoError, Result};

/// Three-component session version supporting NRN relay handoff, playback epochs,
/// and monotonically advancing state revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct SessionVersion {
    pub relay_epoch: u64,
    pub playback_epoch: u64,
    pub state_revision: u64,
}

/// NRN-ready `/v1/resolve` signed assignment binding a `room_id` to a relay URL & key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomAssignment {
    pub room_id: RoomId,
    pub relay_url: String,
    pub relay_pk: PubKey32,
    pub relay_epoch: u64,
    pub lease_until_ms: i64,
    pub coordinator_sig: Sig64,
}

impl RoomAssignment {
    /// Verify `coordinator_sig` under `expected_coordinator_pk` (if provided) or
    /// `self.relay_pk` (in Private/TOFU mode).
    pub fn verify(&self, expected_coordinator_pk: Option<PubKey32>) -> Result<()> {
        normalize_relay_http_url(&self.relay_url)?;
        let signer_pk = expected_coordinator_pk.unwrap_or(self.relay_pk);
        let digest = room_assignment_digest(
            self.room_id,
            &self.relay_url,
            self.relay_pk,
            self.relay_epoch,
            self.lease_until_ms,
        );
        schnorr_verify_digest(signer_pk, &digest, &self.coordinator_sig)
    }

    /// Verify signature AND check that `now_ms <= lease_until_ms`.
    pub fn verify_with_now(
        &self,
        expected_coordinator_pk: Option<PubKey32>,
        now_ms: i64,
    ) -> Result<()> {
        self.verify(expected_coordinator_pk)?;
        if now_ms > self.lease_until_ms {
            return Err(ProtoError::Validation(
                "RoomAssignment lease expired".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{RoomIdentity, sign_room_assignment_with_key};
    use k256::elliptic_curve::Generate;
    use k256::schnorr::SigningKey;

    #[test]
    fn room_assignment_verify_official_and_tofu_and_reject_tamper() {
        let coord_sk = SigningKey::generate_from_rng(&mut crate::crypto::os_rng());
        let coord_pk = PubKey32(coord_sk.verifying_key().to_bytes().into());
        let relay_sk = SigningKey::generate_from_rng(&mut crate::crypto::os_rng());
        let relay_pk = PubKey32(relay_sk.verifying_key().to_bytes().into());
        let room = RoomIdentity::generate().unwrap();

        let assignment = sign_room_assignment_with_key(
            &coord_sk,
            room.room_id(),
            "wss://relay.noctune.app/v1/ws".to_string(),
            relay_pk,
            1,
            2_000_000,
        )
        .unwrap();

        assert!(assignment.verify(Some(coord_pk)).is_ok());
        assert!(assignment.verify_with_now(Some(coord_pk), 1_500_000).is_ok());
        assert!(assignment.verify_with_now(Some(coord_pk), 2_000_001).is_err());

        let wrong_coord = PubKey32(SigningKey::generate_from_rng(&mut crate::crypto::os_rng()).verifying_key().to_bytes().into());
        assert!(assignment.verify(Some(wrong_coord)).is_err());

        // Self-signed TOFU mode
        let tofu_assignment = sign_room_assignment_with_key(
            &relay_sk,
            room.room_id(),
            "ws://127.0.0.1:8787/v1/ws".to_string(),
            relay_pk,
            1,
            2_000_000,
        )
        .unwrap();
        assert!(tofu_assignment.verify(None).is_ok());

        for bad_url in [
            "",
            "ftp://relay.example.com/v1/ws",
            "https://relay.example.com?token=1",
            "https://:8080",
            "javascript:alert(1)",
        ] {
            let bad_assignment = sign_room_assignment_with_key(
                &relay_sk,
                room.room_id(),
                bad_url.to_string(),
                relay_pk,
                1,
                2_000_000,
            )
            .unwrap();
            assert!(
                bad_assignment.verify(None).is_err(),
                "expected relay_url {bad_url:?} to be rejected"
            );
        }
    }
}
