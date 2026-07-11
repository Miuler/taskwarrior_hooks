mod devops;
mod taskwarrior_hooks;

use crate::devops::{addhistorydevops, lsdevops, newdevops, updatedevops, updatestatedevops};
use crate::taskwarrior_hooks::{on_add, on_modify};
use clap::{Parser, Subcommand};
use std::io::{self, Read};
use indicatif::MultiProgress;
use indicatif_log_bridge::LogWrapper;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(name = "devops_hooks", about = "Herramientas Azure DevOps (port de devops.nu)")]
struct Cli {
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
    /// Hook on-modify de Taskwarrior (lee de stdin) - Compatible hacia atrás
    #[command(name = "task-on-modify")]
    TaskOnModify,
    /// Hook on-add de Taskwarrior (lee de stdin) - Compatible hacia atrás
    #[command(name = "task-on-add")]
    TaskOnAdd,
}

#[derive(Subcommand)]
enum TaskSubcommand {
    /// Hook on-modify de Taskwarrior (lee de stdin)
    #[command(name = "on-modify")]
    OnModify,
    /// Hook on-add de Taskwarrior (lee de stdin)
    #[command(name = "on-add")]
    OnAdd,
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
        /// Verbose
        #[arg(short, long)]
        verbose: bool,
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
        /// Verbose
        #[arg(short, long)]
        verbose: bool,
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
    /// Agregar un comentario (historial) a un work item
    Addhistory { id: i64, history: String },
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
}

fn read_stdin() -> String {
    let mut buffer = String::new();
    let _ = io::stdin().read_to_string(&mut buffer);
    buffer
}

fn main() {
    let logger =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
            .build();
    let level = logger.filter();
    let multi = MultiProgress::new();

    LogWrapper::new(multi.clone(), logger)
        .try_init()
        .unwrap();
    log::set_max_level(level);

    // Intentar detectar si se ejecuta como hook por el nombre del ejecutable
    let exe_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();

    if exe_name.contains("task_on_modify") || exe_name.contains("on-modify") {
        let input = read_stdin();
        if let Err(err) = on_modify(&input) {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
        return;
    } else if exe_name.contains("task_on_add") || exe_name.contains("on-add") {
        let input = read_stdin();
        if let Err(err) = on_add(&input) {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
        return;
    }

    let cli = Cli::parse();

    let result = match cli.command {
        Command::Devops { subcommand } => match subcommand {
            DevopsSubcommand::Ls { id, long, transposed, exclude_tw, verbose } => lsdevops(id, long, transposed, exclude_tw, verbose),
            DevopsSubcommand::New { titulo, descripcion, asignado, tags, due_date, rel_ids, verbose } => {
                newdevops(&titulo, &descripcion, &asignado, &tags, &due_date, &rel_ids, verbose)
                    .map(|val| {
                        if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                            println!("{pretty}");
                        }
                    })
            }
            DevopsSubcommand::Updatestate { id, estado } => {
                updatestatedevops(id, &estado)
                    .map(|val| {
                        if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                            println!("{pretty}");
                        }
                    })
            }
            DevopsSubcommand::Update { id, titulo, descripcion, tags, due_date } => {
                updatedevops(id, &titulo, &descripcion, &tags, &due_date, &[])
                    .map(|val| {
                        if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                            println!("{pretty}");
                        }
                    })
            }
            DevopsSubcommand::Addhistory { id, history } => {
                addhistorydevops(id, &history)
                    .map(|val| {
                        if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                            println!("{pretty}");
                        }
                    })
            }
            DevopsSubcommand::Import { ids } => {
                let target = if ids.is_empty() { None } else { Some(ids) };
                crate::taskwarrior_hooks::import_missing_tasks(target)
            }
            DevopsSubcommand::Regularize => {
                crate::taskwarrior_hooks::regularize_tasks()
            }
            DevopsSubcommand::Validate => {
                crate::taskwarrior_hooks::validate_tasks_existence()
            }
            DevopsSubcommand::Resend { ids } => {
                crate::taskwarrior_hooks::resend_tasks_to_ado(ids)
            }
        },
        Command::Task { subcommand } => match subcommand {
            TaskSubcommand::OnModify => {
                let input = read_stdin();
                on_modify(&input)
            }
            TaskSubcommand::OnAdd => {
                let input = read_stdin();
                on_add(&input)
            }
        },
        Command::TaskOnModify => {
            let input = read_stdin();
            on_modify(&input)
        }
        Command::TaskOnAdd => {
            let input = read_stdin();
            on_add(&input)
        }
    };

    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

