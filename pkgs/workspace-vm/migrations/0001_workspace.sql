-- IF NOT EXISTS adopts the identical schema from pre-SQLx installations.
CREATE TABLE IF NOT EXISTS workspace (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    mac TEXT NOT NULL UNIQUE,
    port INTEGER UNIQUE,
    active INTEGER REFERENCES generation(id),
    idle_deadline INTEGER
);

CREATE TABLE IF NOT EXISTS generation (
    id INTEGER PRIMARY KEY,
    workspace INTEGER NOT NULL REFERENCES workspace(id),
    runner TEXT NOT NULL,
    store TEXT NOT NULL,
    UNIQUE(workspace, store)
);
