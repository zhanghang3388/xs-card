-- Targets can be store categories or built-in collections.
CREATE TABLE category_shortcuts (
    target text PRIMARY KEY,
    title text NOT NULL CHECK (char_length(title) <= 16),
    icon text NOT NULL,
    position integer NOT NULL,
    enabled boolean NOT NULL
);
