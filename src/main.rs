mod devops;

use crate::devops::{addhistorydevops, lsdevops, newdevops, updatedevops, updatestatedevops};
use clap::{Parser, Subcommand};


type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(name = "devops_hooks", about = "Herramientas Azure DevOps (port de devops.nu)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Listar work items asignados o relacionados conmigo
    Lsdevops {
        /// Id del work item específico (opcional)
        id: Option<i64>,
        /// Mostrar más columnas (AssignedTo, Tags, CreatedDate)
        #[arg(short, long)]
        long: bool,
        /// Mostrar cada item en formato transpuesto (clave-valor) para detalle completo
        #[arg(short, long)]
        transposed: bool,
        /// Verbose
        #[arg(short, long)]
        verbose: bool,
    },
    /// Crear un work item tipo Task
    Newdevops {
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
    Updatestatedevops {
        id: i64,
        /// Puede ser "Done" o "Closed" dependiendo del proceso de tu proyecto
        #[arg(default_value = "Done")]
        estado: String,
    },
    /// Actualizar título, descripción, tags y fecha límite de un work item
    Updatedevops {
        id: i64,
        titulo: String,
        descripcion: String,
        tags: String,
        due_date: String,
    },
    /// Agregar un comentario (historial) a un work item
    Addhistorydevops { id: i64, history: String },
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Lsdevops { id, long, transposed, verbose } => lsdevops(id, long, transposed, verbose),
        Command::Newdevops { titulo, descripcion, asignado, tags, due_date, rel_ids, verbose } => {
            newdevops(&titulo, &descripcion, &asignado, &tags, &due_date, &rel_ids, verbose)
        }
        Command::Updatestatedevops { id, estado } => updatestatedevops(id, &estado),
        Command::Updatedevops { id, titulo, descripcion, tags, due_date } => {
            updatedevops(id, &titulo, &descripcion, &tags, &due_date)
        }
        Command::Addhistorydevops { id, history } => addhistorydevops(id, &history),
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

