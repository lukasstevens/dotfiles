CREATE TABLE IF NOT EXISTS service_install (
    workspace INTEGER PRIMARY KEY REFERENCES workspace(id),
    revision TEXT NOT NULL
);
