-- Users log in with their e-mail address (spec S10).
-- Renames users.username to email: the rows, password hashes and sessions are kept.

ALTER TABLE users RENAME COLUMN username TO email;

-- The old constraints were case-sensitive and accepted any name.
ALTER TABLE users DROP CONSTRAINT users_username_key;
ALTER TABLE users DROP CONSTRAINT users_username_check;

-- Unique without regard to case: Ana@Example.com and ana@example.com are the same user.
CREATE UNIQUE INDEX users_email_key ON users (lower(email));

-- Basic format check: one "@", no spaces, a dot in the domain, at most 254 characters.
-- NOT VALID: rows created before this migration are kept as they are (an operator can
-- replace them from the web); every new or changed row must pass.
ALTER TABLE users ADD CONSTRAINT users_email_check
    CHECK (length(email) <= 254 AND email ~ '^[^@[:space:]]+@[^@[:space:]]+\.[^@[:space:]]+$')
    NOT VALID;
