use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use colored::Colorize;
use fmtsize::{Conventional, FmtSize as _};
use maf_core::server::RoomHostImpl;
use maf_schemas::apps::{JsonMetaEntry, MetaVisibility, RoomKey};
use tokio::io::AsyncWriteExt;

use crate::api::AppState;
use crate::storage::repos::user_repo;

pub struct DevConsole {
    state: AppState,
}

macro_rules! dev_print {
    ($($arg:tt)*) => {
        print!("{} ", "[dev]".dimmed());
        println!($($arg)*);
    };
}

impl DevConsole {
    pub fn new(state: AppState) -> Self {
        tracing::info!("Development console started. Type `help` for commands.");

        Self { state }
    }

    pub async fn run(self) -> anyhow::Result<()> {
        // Read stdin on a plain OS thread rather than with `tokio::io::stdin()`. Tokio's stdin is a
        // blocking read on the runtime's blocking pool that can't be cancelled, and the runtime
        // waits for it on shutdown, so Ctrl-C would hang until Enter was pressed. A detached
        // thread doesn't hold up the runtime and dies with the process.
        let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
        std::thread::Builder::new()
            .name("dev-console-stdin".into())
            .spawn(move || {
                use std::io::BufRead;
                for line in std::io::stdin().lock().lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })?;

        let cancel = self.state.cancel_token().clone();

        loop {
            tokio::io::stdout().flush().await?;

            let input = tokio::select! {
                line = lines.recv() => match line {
                    Some(line) => line,
                    // stdin closed (EOF); nothing more to read.
                    None => return Ok(()),
                },
                () = cancel.cancelled() => return Ok(()),
            };

            let command = input.trim();
            if command.is_empty() {
                continue;
            }

            match command {
                "help" | "?" => {
                    const COMMANDS: &[(&str, &str)] = &[
                        ("help | ?", "Shows this help message"),
                        ("state | s", "Dumps the current state of the application"),
                        ("users | u", "Lists all users in the database"),
                    ];

                    dev_print!("Available commands:");
                    for (cmd, desc) in COMMANDS {
                        dev_print!("{} - {}", cmd, desc.dimmed());
                    }
                }
                "state" | "s" => self.handle_state_command().await,
                "users" | "u" => self.handle_users_command().await?,
                _ => {
                    dev_print!("Unknown command: `{}`", command);
                    dev_print!("Type `help` for a list of commands.");
                }
            }
        }
    }

    async fn handle_state_command(&self) {
        dev_print!("Current application state:");
        dev_print!("{}: {:?}", "Environment".bold(), self.state.environment());

        let last_activity_display = chrono::Utc::now()
            .signed_duration_since(
                chrono::DateTime::<chrono::Utc>::from_timestamp(
                    self.state.last_activity().try_into().unwrap_or(i64::MAX),
                    0,
                )
                .expect("time broke"),
            )
            .num_seconds();

        dev_print!(
            "{}: {:?} ({} second{} ago)",
            "Last activity".bold(),
            self.state.last_activity(),
            last_activity_display,
            if last_activity_display == 1 { "" } else { "s" }
        );

        let rooms = self.state.room_storage().rooms_map().await;
        dev_print!(
            "{}: {}",
            "Rooms".bold(),
            if rooms.is_empty() {
                "(None)".dimmed()
            } else {
                format!("({} rooms)", rooms.len()).dimmed()
            }
        );

        for (id, room) in rooms.iter() {
            dev_print!(
                "- {} {} {} / {}",
                id,
                format!(
                    "[key {}]",
                    room.keys()
                        .read()
                        .await
                        .iter()
                        .map(|key| match key {
                            RoomKey::Custom(s) => s.to_string(),
                            RoomKey::Default => "default".to_string(),
                        })
                        .collect::<Vec<String>>()
                        .join(" / ")
                )
                .dimmed(),
                format!("({}/{})", room.app().org, room.app().app).dimmed(),
                format!(
                    "{} reserved ram | {} wasm table entries",
                    (room.resource_usage().memory_usage.load(Ordering::Relaxed) as u64)
                        .fmt_size(Conventional),
                    (room.resource_usage().table_usage.load(Ordering::Relaxed) as u64)
                )
            );
            dev_print!(
                "  - Meta: {}",
                room.meta_storage()
                    .list::<BTreeMap<String, JsonMetaEntry>>(MetaVisibility::Private)
                    .await
                    .iter()
                    .map(|(k, v)| format!("{} {:?} ({:?})", k, v.value, v.visibility))
                    .collect::<Vec<_>>()
                    .join(", ")
                    .dimmed()
            );
        }

        for (app, room_id) in self
            .state
            .room_storage()
            .auto_created_rooms_map()
            .await
            .iter()
        {
            match rooms.get(room_id) {
                Some(room) => {
                    dev_print!(
                        "{} room {} {} is autocreated",
                        "+".bold().blue(),
                        room_id,
                        format!("({}/{})", room.app().org, room.app().app).dimmed()
                    );
                }
                None => {
                    dev_print!(
                        "{} room {} {} is autocreated but not found in main storage",
                        "!".bold().red(),
                        room_id,
                        format!("({}/{})", app.org, app.app).dimmed()
                    );
                }
            }
        }

        for (app, room_ids) in self
            .state
            .room_storage()
            .api_created_rooms_map()
            .await
            .iter()
        {
            if room_ids.is_empty() {
                continue;
            }

            dev_print!(
                "+ app {} has {} api-created rooms",
                format!("({}/{})", app.org, app.app).dimmed(),
                room_ids.len()
            );

            for room_id in room_ids {
                match rooms.get(room_id) {
                    Some(_) => {
                        dev_print!("  - room {}", room_id);
                    }
                    None => {
                        dev_print!(
                            "  {} room {} {} is api-created but not found in main storage",
                            "!".bold().red(),
                            room_id,
                            format!("({}/{})", app.org, app.app).dimmed()
                        );
                    }
                }
            }
        }
    }

    async fn handle_users_command(&self) -> anyhow::Result<()> {
        let users = user_repo::internal_get_all_users(self.state.db()).await?;

        dev_print!("Users in the database:");
        for user in users {
            dev_print!(
                "- ID: {}, Username: {}, Name: {}",
                user.id,
                user.username.unwrap_or_else(|| "<not chosen>".to_string()),
                user.name
            );
        }

        Ok(())
    }
}
