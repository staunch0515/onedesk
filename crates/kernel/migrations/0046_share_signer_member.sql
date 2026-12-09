-- Stage 7 §13 (D849): a writer of a shared box signing in an organisation's name — which membership it signed with,
-- so the keeper can cut that writer off once the organisation revokes the membership.
ALTER TABLE share_signers ADD COLUMN member TEXT;
