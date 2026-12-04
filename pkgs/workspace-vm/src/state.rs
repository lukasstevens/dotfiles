use super::*;
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};

/// Per-workspace replacements for the profile's VM size; `None` keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resources {
    pub cpus: Option<u32>,
    pub memory_mib: Option<u32>,
}

#[derive(Debug)]
pub struct Workspace {
    pub id: i64,
    pub path: String,
    pub mac: String,
    pub port: u16,
    pub resources: Resources,
}

pub struct Generation {
    pub id: i64,
    pub runner: String,
    pub store: String,
}

pub struct State {
    pub root: PathBuf,
    db: SqlitePool,
}

impl State {
    pub fn database_path(root: &Path) -> PathBuf {
        root.join("state.sqlite3")
    }

    pub fn lifecycle_lock(&self, workspace_id: i64) -> Result<File> {
        file(&self.dir(workspace_id).join("launch.lock"))
    }

    pub fn session_lock(&self, workspace_id: i64) -> Result<File> {
        file(&self.dir(workspace_id).join("sessions.lock"))
    }

    pub async fn open(root: PathBuf) -> Result<Self> {
        if !root.is_absolute() {
            return Err("state directory must be absolute".into());
        }
        mkdir(&root)?;
        let root = root.canonicalize()?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        // SQLite's SQLx migrator does not serialize competing migrators. Keep
        // this process lock only for startup, not for subsequent queries.
        let migration_lock = file(&root.join("migrate.lock"))?;
        migration_lock.lock()?;
        let options = SqliteConnectOptions::new()
            .filename(Self::database_path(&root))
            .create_if_missing(true)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(10));
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        // Old releases tracked versions using this pragma. Don't adopt a DB
        // from an unknown release. From here on SQLx tracks versions/checksums.
        if sqlx::query_scalar!("PRAGMA user_version")
            .fetch_one(&db)
            .await?
            .ok_or("missing SQLite user_version")?
            > 2
        {
            return Err("state database belongs to a newer workspace-vm".into());
        }
        sqlx::migrate!().run(&db).await?;
        Ok(Self { root, db })
    }

    pub async fn installed(&self, workspace_id: i64, revision: &str) -> Result<bool> {
        Ok(sqlx::query_scalar!(r#"SELECT EXISTS(SELECT 1 FROM service_install WHERE workspace=? AND revision=?) AS "installed!: bool""#, workspace_id, revision).fetch_one(&self.db).await?)
    }

    pub async fn record_install(&self, workspace_id: i64, revision: &str) -> Result<()> {
        sqlx::query!(
            "INSERT OR REPLACE INTO service_install(workspace,revision) VALUES(?,?)",
            workspace_id,
            revision
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn find(&self, path: &str) -> Result<Option<i64>> {
        Ok(
            sqlx::query_scalar!(r#"SELECT id AS "id!" FROM workspace WHERE path=?"#, path)
                .fetch_optional(&self.db)
                .await?,
        )
    }

    pub async fn ensure(&self, path: &str) -> Result<Workspace> {
        let mut transaction = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let workspace_id = match sqlx::query_scalar!(
            r#"SELECT id AS "id!" FROM workspace WHERE path=?"#,
            path
        )
        .fetch_optional(&mut *transaction)
        .await?
        {
            Some(id) => id,
            None => loop {
                let port = if cfg!(target_os = "linux") {
                    Some(i64::from(
                        std::net::TcpListener::bind(("127.0.0.1", 0))?
                            .local_addr()?
                            .port(),
                    ))
                } else {
                    None
                };
                if let Some(id) = sqlx::query_scalar!(r#"INSERT OR IGNORE INTO workspace(path,mac,port) VALUES (?,lower(hex(randomblob(5))),?) RETURNING id AS "id!""#,path,port).fetch_optional(&mut *transaction).await? { break id; }
            },
        };
        transaction.commit().await?;
        self.workspace(workspace_id).await
    }

    pub async fn workspace(&self, workspace_id: i64) -> Result<Workspace> {
        let row = sqlx::query!(
            "SELECT path, mac, port, cpus, memory_mib FROM workspace WHERE id=?",
            workspace_id
        )
        .fetch_one(&self.db)
        .await?;
        let octets = row
            .mac
            .as_bytes()
            .chunks(2)
            .map(String::from_utf8_lossy)
            .collect::<Vec<_>>();
        Ok(Workspace {
            id: workspace_id,
            path: row.path,
            mac: format!("02:{}", octets.join(":")),
            port: row.port.unwrap_or(0).try_into()?,
            resources: Resources {
                cpus: row.cpus.map(u32::try_from).transpose()?,
                memory_mib: row.memory_mib.map(u32::try_from).transpose()?,
            },
        })
    }

    pub async fn set_resources(&self, workspace_id: i64, resources: Resources) -> Result<()> {
        sqlx::query!(
            "UPDATE workspace SET cpus=?,memory_mib=? WHERE id=?",
            resources.cpus,
            resources.memory_mib,
            workspace_id
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub fn dir(&self, workspace_id: i64) -> PathBuf {
        self.root.join(format!("w{workspace_id}"))
    }

    // The VM profile relies on this nesting to keep images that outlive a
    // generation, such as the guest home, in the workspace directory.
    pub fn gen_dir(&self, workspace_id: i64, generation_id: i64) -> PathBuf {
        self.dir(workspace_id).join(format!("g{generation_id}"))
    }

    pub async fn active(&self, workspace_id: i64) -> Result<Option<Generation>> {
        Ok(sqlx::query_as!(Generation, "SELECT g.id, g.runner, g.store FROM generation g JOIN workspace w ON w.active=g.id AND w.id=g.workspace WHERE w.id=?", workspace_id).fetch_optional(&self.db).await?)
    }

    pub async fn prepare(&self, workspace_id: i64, runner: &str, store: &str) -> Result<i64> {
        let mut transaction = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let generation_id = sqlx::query_scalar!(r#"INSERT INTO generation(workspace,runner,store) VALUES(?,?,?) ON CONFLICT(workspace,store) DO UPDATE SET runner=excluded.runner RETURNING id AS "id!""#,workspace_id,runner,store).fetch_one(&mut *transaction).await?;
        sqlx::query!(
            "UPDATE workspace SET active=?,idle_deadline=NULL WHERE id=?",
            generation_id,
            workspace_id
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(generation_id)
    }

    pub async fn clear_idle(&self, workspace_id: i64) -> Result<()> {
        sqlx::query!(
            "UPDATE workspace SET idle_deadline=NULL WHERE id=?",
            workspace_id
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn expired(&self, workspace_id: i64) -> Result<bool> {
        Ok(sqlx::query_scalar!(r#"UPDATE workspace SET idle_deadline=coalesce(idle_deadline,unixepoch()+900) WHERE id=? RETURNING idle_deadline<=unixepoch() AS "expired!: bool""#,workspace_id).fetch_one(&self.db).await?)
    }

    pub async fn ids(&self) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar!("SELECT id FROM workspace ORDER BY id")
            .fetch_all(&self.db)
            .await?)
    }
}
