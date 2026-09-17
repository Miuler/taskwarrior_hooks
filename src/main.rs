mod devops;
mod taskwarrior_hooks;

use crate::devops::{addhistorydevops, lsdevops, newdevops, updatedevops, updatestatedevops};
use crate::taskwarrior_hooks::{on_add, on_modify};
use clap::{Parser, Subcommand};
use indicatif::MultiProgress;
use indicatif_log_bridge::LogWrapper;
use log::{error, info};
use std::io::{self, Read};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn cli_styles() -> clap::builder::Styles {
    use clap::builder::styling::{AnsiColor, Effects, Styles};
    Styles::styled()
        .header(AnsiColor::Green.on_default() | Effects::BOLD)
        .usage(AnsiColor::Green.on_default() | Effects::BOLD)
        .literal(AnsiColor::Blue.on_default() | Effects::BOLD)
        .placeholder(AnsiColor::Cyan.on_default())
}

#[derive(Parser)]
#[command(
    name = "devops_task",
    about = "Herramientas Azure DevOps (port de devops.nu)",
    styles = cli_styles()
)]
struct Cli {
    /// Activar modo verbose con nivel de logs DEBUG
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Operaciones de Azure DevOps
    Devops {
        #[command(subcommand)]
        subcommand: DevopsSubcommand,
    },
    /// Operaciones de Taskwarrior (Hooks)
    Task {
        #[command(subcommand)]
        subcommand: TaskSubcommand,
    },
}

#[derive(Subcommand)]
enum TaskSubcommand {
    /// Hook on-modify de Taskwarrior (lee de stdin)
    #[command(name = "on-modify")]
    OnModify,
    /// Hook on-add de Taskwarrior (lee de stdin)
    #[command(name = "on-add")]
    OnAdd,
    /// Importar tareas de ADO pendientes en Taskwarrior (o específicas por ID)
    Import {
        /// IDs de los work items específicos a importar
        ids: Vec<i64>,
    },
    /// Regularizar tareas locales sincronizando las anotaciones y el UDA 'ado_id'
    Regularize,
    /// Validar la existencia de los tickets de ADO vinculados en Taskwarrior
    Validate,
    /// Reenviar/recrear tareas de Taskwarrior en Azure DevOps por sus IDs/UUIDs
    Resend {
        /// IDs o UUIDs de las tareas a reenviar
        ids: Vec<String>,
    },
    /// Agregar un comentario (historial) a un work item
    Addhistory { id: i64, history: String },
}

#[derive(Subcommand)]
enum DevopsSubcommand {
    /// Listar work items asignados o relacionados conmigo
    Ls {
        /// Id del work item específico (opcional)
        id: Option<i64>,
        /// Mostrar más columnas (AssignedTo, Tags, CreatedDate)
        #[arg(short, long)]
        long: bool,
        /// Mostrar cada item en formato transpuesto (clave-valor) para detalle completo
        #[arg(short, long)]
        transposed: bool,
        /// Excluir tareas que ya están importadas en Taskwarrior (tienen ADO ID anotado)
        #[arg(short = 'e', long = "exclude-tw")]
        exclude_tw: bool,
        /// Mostrar salida en formato JSON
        #[arg(short, long)]
        json: bool,
    },
    /// Crear un work item tipo Task
    New {
        titulo: String,
        #[arg(default_value = "Creado desde Taskwarrior")]
        descripcion: String,
        #[arg(default_value = "hectormiuler.malpica@kyndryl.com")]
        asignado: String,
        /// Ej: "frontend, backend, urgente"
        #[arg(default_value = "")]
        tags: String,
        /// Ej: "2026-03-14T12:00:00Z"
        #[arg(default_value = "")]
        due_date: String,
        /// Ids de work items padre (relación Parent)
        rel_ids: Vec<String>,
    },
    /// Actualizar el estado de un work item
    Updatestate {
        id: i64,
        /// Puede ser "Done" o "Closed" dependiendo del proceso de tu proyecto
        #[arg(default_value = "Done")]
        estado: String,
    },
    /// Actualizar título, descripción, tags y fecha límite de un work item
    Update {
        id: i64,
        titulo: String,
        descripcion: String,
        tags: String,
        due_date: String,
    },
}

fn read_stdin() -> String {
    let mut buffer = String::new();
    let _ = io::stdin().read_to_string(&mut buffer);
    buffer
}

fn main() {
    let mut args: Vec<String> = std::env::args().collect();
    let exe_name = std::path::Path::new(&args[0])
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    match exe_name {
        "lsdevops" => {
            args.insert(1, "devops".to_string());
            args.insert(2, "ls".to_string());
        }
        "newdevops" => {
            args.insert(1, "devops".to_string());
            args.insert(2, "new".to_string());
        }
        "updatedevops" => {
            args.insert(1, "devops".to_string());
            args.insert(2, "update".to_string());
        }
        "updatestatedevops" => {
            args.insert(1, "devops".to_string());
            args.insert(2, "updatestate".to_string());
        }
        _ => {}
    }

    let cli = Cli::parse_from(args);

    let mut builder = if cli.verbose {
        let mut b =
            env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug"));
        if let Ok(rust_log) = std::env::var("RUST_LOG") {
            if let Ok(user_level) = rust_log.parse::<log::LevelFilter>() {
                if user_level < log::LevelFilter::Debug {
                    b.filter_level(log::LevelFilter::Debug);
                }
            }
        } else {
            b.filter_level(log::LevelFilter::Debug);
        }
        b
    } else {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
    };

    let logger = builder.build();
    let level = logger.filter();
    let multi = MultiProgress::new();

    LogWrapper::new(multi.clone(), logger).try_init().unwrap();
    log::set_max_level(level);

    let result = match cli.command {
        Command::Devops { subcommand } => match subcommand {
            DevopsSubcommand::Ls {
                id,
                long,
                transposed,
                exclude_tw,
                json,
            } => lsdevops(id, long, transposed, exclude_tw, json, cli.verbose),
            DevopsSubcommand::New {
                titulo,
                descripcion,
                asignado,
                tags,
                due_date,
                rel_ids,
            } => newdevops(
                &titulo,
                &descripcion,
                &asignado,
                &tags,
                &due_date,
                &rel_ids,
                cli.verbose,
            )
            .map(|val| {
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    info!("{pretty}");
                }
            }),
            DevopsSubcommand::Updatestate { id, estado } => {
                updatestatedevops(id, &estado).map(|val| {
                    if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                        info!("{pretty}");
                    }
                })
            }
            DevopsSubcommand::Update {
                id,
                titulo,
                descripcion,
                tags,
                due_date,
            } => updatedevops(id, &titulo, &descripcion, &tags, &due_date, &[]).map(|val| {
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    info!("{pretty}");
                }
            }),
        },
        Command::Task { subcommand } => match subcommand {
            TaskSubcommand::OnModify => {
                let input = read_stdin();
                on_modify(&input).map(|json| println!("{json}"))
            }
            TaskSubcommand::OnAdd => {
                let input = read_stdin();
                on_add(&input).map(|json| println!("{json}"))
            }
            TaskSubcommand::Import { ids } => {
                let target = if ids.is_empty() { None } else { Some(ids) };
                crate::taskwarrior_hooks::import_missing_tasks(target)
            }
            TaskSubcommand::Regularize => crate::taskwarrior_hooks::regularize_tasks(),
            TaskSubcommand::Validate => crate::taskwarrior_hooks::validate_tasks_existence(),
            TaskSubcommand::Resend { ids } => crate::taskwarrior_hooks::resend_tasks_to_ado(ids),
            TaskSubcommand::Addhistory { id, history } => {
                addhistorydevops(id, &history).map(|val| {
                    if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                        info!("{pretty}");
                    }
                })
            }
        },
    };

    if let Err(err) = result {
        error!("error: {err}");
        std::process::exit(1);
    }
}
