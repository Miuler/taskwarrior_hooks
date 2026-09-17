use crate::taskwarrior_hooks::util::{
    add_annotations, complete_in_ado, create_in_ado, get_ado_id, get_ado_id_from_annotations,
    has_in_ado, unlink_task_from_ado, update_in_ado, update_in_ado_add_history,
    update_in_ado_status,
};
use log::info;
use serde_json::{Value, json};
use std::process::Command;
use std::string::ToString;

mod util {
    use log::info;
    use serde_json::{Value, json};
    use std::process::Command;

    /// Formatea una fecha en formato Taskwarrior (ej. 20260711T073236Z) a formato ADO (2026-07-11T07:32:36Z)
    fn format_due(due: &str) -> String {
        if due.len() >= 15 && !due.contains('-') && !due.contains(':') {
            let y = &due[0..4];
            let mon = &due[4..6];
            let day = &due[6..8];
            let hour = &due[9..11];
            let min = &due[11..13];
            let sec = &due[13..15];
            format!("{y}-{mon}-{day}T{hour}:{min}:{sec}Z")
        } else {
            due.to_string()
        }
    }

    /// Filtra los tags de la tarea eliminando "devops"
    fn get_clean_tags(tags: &[Value]) -> Vec<String> {
        tags.iter()
            .filter_map(|t| t.as_str())
            .filter(|&t| t != "devops")
            .map(|t| t.to_string())
            .collect()
    }

    /// Obtiene el título de la descripción (hasta el primer punto y máximo 95 caracteres)
    fn get_title(description: &str) -> String {
        let title = if let Some(pos) = description.find('.') {
            &description[..pos]
        } else {
            description
        };

        if title.chars().count() > 95 {
            title.chars().take(95).collect()
        } else {
            title.to_string()
        }
    }

    /// Construye el string de tags para ADO
    fn build_ado_tags(task: &Value) -> String {
        let mut clean_tags = if let Some(tags_arr) = task.get("tags").and_then(|t| t.as_array()) {
            get_clean_tags(tags_arr)
        } else {
            Vec::new()
        };

        if let Some(project) = task.get("project").and_then(|p| p.as_str()) {
            clean_tags.push(project.to_string());
        }

        clean_tags.join(", ")
    }

    /// Agrega anotaciones a la tarea con el ID y Link de ADO
    pub(super) fn add_annotations(task: &mut Value, ado_id: i64, ado_link: &str) {
        let now_tw = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let annotation_ado = json!({
            "entry": now_tw,
            "description": format!("ADO ID: {ado_id}")
        });
        let annotation_link = json!({
            "entry": now_tw,
            "description": format!("ADO Link: {ado_link}")
        });

        if let Some(annotations) = task.get_mut("annotations").and_then(|a| a.as_array_mut()) {
            annotations.push(annotation_ado);
            annotations.push(annotation_link);
        } else {
            if let Some(obj) = task.as_object_mut() {
                obj.insert(
                    "annotations".to_string(),
                    json!([annotation_ado, annotation_link]),
                );
            }
        }
    }

    /// Ejecuta 'task <id_or_uuid> export' para obtener el JSON de una tarea
    fn export_task(id_or_uuid: &str) -> crate::Result<Value> {
        let output = Command::new("task")
            .arg(id_or_uuid)
            .arg("export")
            .output()?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Failed to export task {id_or_uuid}: {err}").into());
        }

        let json_str = String::from_utf8_lossy(&output.stdout);
        let mut tasks: Vec<Value> = serde_json::from_str(&json_str)?;
        if tasks.is_empty() {
            return Err(format!("No task found for {id_or_uuid}").into());
        }
        Ok(tasks.remove(0))
    }

    /// Obtiene los IDs de ADO de las tareas dependientes
    fn get_depends_ids(ids: &[Value]) -> Vec<String> {
        let mut ado_ids = Vec::new();
        for id_val in ids {
            if let Some(id_str) = id_val.as_str() {
                match export_task(id_str) {
                    Ok(dep_task) => {
                        if let Some(annotations) =
                            dep_task.get("annotations").and_then(|a| a.as_array())
                        {
                            let ado_id = get_ado_id_from_annotations(annotations);
                            if ado_id >= 0 {
                                ado_ids.push(ado_id.to_string());
                            }
                        }
                    }
                    Err(e) => {
                        info!("Warning: Failed to export dependent task {id_str}: {e}");
                    }
                }
            }
        }
        ado_ids
    }

    /// Obtiene el ID de ADO usando el nuevo formato de anotación
    fn get_ado_id_from_annotations_new(annotations: &[Value]) -> i64 {
        for ann in annotations {
            if let Some(desc) = ann.get("description").and_then(|d| d.as_str()) {
                if desc.starts_with("ADO ID: ") {
                    let first_part = desc.split(" | ").next().unwrap_or("");
                    let id_str = first_part.trim_start_matches("ADO ID: ");
                    if let Ok(id) = id_str.parse::<i64>() {
                        return id;
                    }
                }
            }
        }
        -1
    }

    /// Obtiene el ID de ADO usando el antiguo formato de anotación
    fn get_ado_id_from_annotations_old(annotations: &[Value]) -> i64 {
        for ann in annotations {
            if let Some(desc) = ann.get("description").and_then(|d| d.as_str()) {
                if desc.starts_with("ADO: ") {
                    let first_part = desc.split(" | ").next().unwrap_or("");
                    let id_str = first_part.trim_start_matches("ADO: ");
                    if let Ok(id) = id_str.parse::<i64>() {
                        return id;
                    }
                }
            }
        }
        -1
    }

    /// Obtiene el ID de ADO desde las anotaciones
    pub(super) fn get_ado_id_from_annotations(annotations: &[Value]) -> i64 {
        let id = get_ado_id_from_annotations_new(annotations);
        if id < 0 {
            get_ado_id_from_annotations_old(annotations)
        } else {
            id
        }
    }

    /// Obtiene el ID de ADO desde el UDA 'ado_id' o 'ADO_ID', y si no existe, desde las anotaciones
    pub(super) fn get_ado_id(task: &Value) -> i64 {
        if let Some(ado_id_val) = task.get("ado_id") {
            if let Some(id) = ado_id_val.as_i64() {
                return id;
            }
            if let Some(id_str) = ado_id_val.as_str() {
                if let Ok(id) = id_str.parse::<i64>() {
                    return id;
                }
            }
        }
        if let Some(ado_id_val) = task.get("ADO_ID") {
            if let Some(id) = ado_id_val.as_i64() {
                return id;
            }
            if let Some(id_str) = ado_id_val.as_str() {
                if let Ok(id) = id_str.parse::<i64>() {
                    return id;
                }
            }
        }
        if let Some(annotations) = task.get("annotations").and_then(|a| a.as_array()) {
            get_ado_id_from_annotations(annotations)
        } else {
            -1
        }
    }

    /// Comprueba si la tarea está en Azure DevOps
    pub(super) fn has_in_ado(task: &Value) -> bool {
        if let Some(tags) = task.get("tags").and_then(|t| t.as_array()) {
            if tags.iter().any(|t| t.as_str() == Some("devops")) {
                return true;
            }
        }
        get_ado_id(task) >= 0
    }

    /// Crea o actualiza una tarea en Azure DevOps
    fn create_or_update_in_ado(task: &Value, ado_id: Option<i64>) -> crate::Result<Value> {
        info!("create_or_update_in_ado");
        let ado_tags = build_ado_tags(task);
        let ado_due = if let Some(due) = task.get("due").and_then(|d| d.as_str()) {
            format_due(due)
        } else {
            "".to_string()
        };

        let description = task
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        let title = get_title(description);
        let description_html = format!("<pre>{description}</pre>");

        let depends_arr = task.get("depends").and_then(|d| d.as_array());
        info!("Dependencias: ({:?})", depends_arr);
        let rel_ids = if let Some(deps) = depends_arr {
            get_depends_ids(deps)
        } else {
            Vec::new()
        };
        info!("IDs relacionados: ({:?})", rel_ids);

        match ado_id {
            None => crate::devops::newdevops(
                &title,
                &description_html,
                "hectormiuler.malpica@kyndryl.com",
                &ado_tags,
                &ado_due,
                &rel_ids,
                false, // verbose
            ),
            Some(id) => crate::devops::updatedevops(
                id,
                &title,
                &description_html,
                &ado_tags,
                &ado_due,
                &rel_ids,
            ),
        }
    }

    /// Crea una tarea en Azure DevOps y le agrega las anotaciones necesarias
    pub(super) fn create_in_ado(mut task: Value) -> crate::Result<Value> {
        match create_or_update_in_ado(&task, None) {
            Ok(result) => {
                let ado_id = result.get("ID").and_then(|id| id.as_i64()).unwrap_or(-1);
                let ado_link = result.get("Link").and_then(|l| l.as_str()).unwrap_or("");
                add_annotations(&mut task, ado_id, ado_link);
                task["ado_id"] = json!(ado_id.to_string());
                Ok(task)
            }
            Err(err) => {
                info!("{err}");
                info!("Error: No se pudo contactar a Azure DevOps para crear la tarea.");
                Err(err)
            }
        }
    }

    pub(super) fn update_in_ado(new_task: &Value, original_task: &Value) -> crate::Result<()> {
        info!("== update_in_ado ==");

        let annotations = original_task.get("annotations").and_then(|a| a.as_array());
        let ado_id = annotations
            .map(|a| get_ado_id_from_annotations(a))
            .unwrap_or(-1);
        let in_ado = ado_id >= 0;
        info!("In ADO?: {in_ado}");

        if in_ado {
            info!("Esta en ADO, comprobando si cambio la descripcion o la fecha");
            let desc_changed = original_task.get("description") != new_task.get("description");
            let due_changed = original_task.get("due") != new_task.get("due");
            let annotations_changed =
                original_task.get("annotations") != new_task.get("annotations");
            let tags_changed = original_task.get("tags") != new_task.get("tags");
            let depends_changed = original_task.get("depends") != new_task.get("depends");

            if desc_changed || due_changed || annotations_changed || tags_changed || depends_changed
            {
                create_or_update_in_ado(new_task, Some(ado_id))?;
            } else {
                info!("NO SE ENCONTRARON CAMBIOS");
            }
        }
        Ok(())
    }

    /// Comprueba si una anotación ya existe o es de tipo ADO
    fn annotation_exists_or_is_ado(annotations: &[Value], description: &str) -> bool {
        if description.starts_with("ADO") {
            return true;
        }
        annotations
            .iter()
            .any(|a| a.get("description").and_then(|d| d.as_str()) == Some(description))
    }

    /// Cierra la tarea en Azure DevOps pasándola a Done
    pub(super) fn complete_in_ado(task_to_return: &Value) -> crate::Result<()> {
        if let Some(annotations) = task_to_return.get("annotations").and_then(|a| a.as_array()) {
            let ado_id = get_ado_id_from_annotations(annotations);
            if ado_id >= 0 {
                crate::devops::updatestatedevops(ado_id, "Done")?;
            }
        }
        Ok(())
    }

    /// Sincroniza el estado de progreso en Azure DevOps (In Progress / To Do)
    pub(super) fn update_in_ado_status(
        task_to_return: &Value,
        was_active: bool,
        is_active: bool,
    ) -> crate::Result<()> {
        if let Some(annotations) = task_to_return.get("annotations").and_then(|a| a.as_array()) {
            let ado_id = get_ado_id_from_annotations(annotations);
            if ado_id >= 0 {
                // Caso A: Tarea iniciada (Active)
                if !was_active && is_active {
                    crate::devops::updatestatedevops(ado_id, "In Progress")?;
                }
                // Caso B: Tarea detenida
                let status = task_to_return
                    .get("status")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                if was_active && !is_active && status == "pending" {
                    crate::devops::updatestatedevops(ado_id, "To Do")?;
                }
            }
        }
        Ok(())
    }

    /// Agrega como comentarios en ADO las nuevas anotaciones de Taskwarrior
    pub(super) fn update_in_ado_add_history(
        task_to_return: &Value,
        original_task: &Value,
    ) -> crate::Result<()> {
        if let Some(annotations) = task_to_return.get("annotations").and_then(|a| a.as_array()) {
            let ado_id = get_ado_id_from_annotations(annotations);
            info!("ado_id: {ado_id}");
            if ado_id < 0 {
                return Ok(());
            }

            let orig_annotations = original_task
                .get("annotations")
                .and_then(|a| a.as_array())
                .map(|a| a.as_slice())
                .unwrap_or(&[]);

            for ann in annotations {
                if let Some(desc) = ann.get("description").and_then(|d| d.as_str()) {
                    let exist = annotation_exists_or_is_ado(orig_annotations, desc);
                    info!("exist or is ADO: {exist} | desc: {desc}");
                    if !exist {
                        crate::devops::addhistorydevops(ado_id, desc)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Desvincula una tarea de Azure DevOps eliminando el tag devops y las anotaciones relacionadas
    pub(super) fn unlink_task_from_ado(task: &mut Value) {
        if let Some(obj) = task.as_object_mut() {
            obj.remove("ado_id");
            obj.remove("ADO_ID");
        }
        if let Some(tags) = task.get_mut("tags").and_then(|t| t.as_array_mut()) {
            tags.retain(|t| t.as_str() != Some("devops"));
        }
        if let Some(annotations) = task.get_mut("annotations").and_then(|a| a.as_array_mut()) {
            annotations.retain(|ann| {
                if let Some(desc) = ann.get("description").and_then(|d| d.as_str()) {
                    !desc.starts_with("ADO ID: ")
                        && !desc.starts_with("ADO Link: ")
                        && !desc.starts_with("ADO: ")
                } else {
                    true
                }
            });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn test_format_due() {
            assert_eq!(format_due("20260711T073236Z"), "2026-07-11T07:32:36Z");
            assert_eq!(format_due("2026-07-11T07:32:36Z"), "2026-07-11T07:32:36Z");
            assert_eq!(format_due("short"), "short");
        }

        #[test]
        fn test_get_clean_tags() {
            let tags = json!(["devops", "emisor", "other"]);
            let clean = get_clean_tags(tags.as_array().unwrap());
            assert_eq!(clean, vec!["emisor", "other"]);
        }

        #[test]
        fn test_get_title() {
            assert_eq!(
                get_title("This is a description. And this is more."),
                "This is a description"
            );
            assert_eq!(get_title("Short description"), "Short description");
            let long_desc = "a".repeat(100);
            assert_eq!(get_title(&long_desc).len(), 95);
        }

        #[test]
        fn test_get_ado_id_from_annotations() {
            let ann_new = json!([
                {"entry": "20260314T025934Z", "description": "ADO ID: 2862025"},
                {"entry": "20260314T025935Z", "description": "Link: https://example.com"}
            ]);
            assert_eq!(
                get_ado_id_from_annotations(ann_new.as_array().unwrap()),
                2862025
            );

            let ann_old = json!([
                {"entry": "20260314T025934Z", "description": "ADO: 123456"}
            ]);
            assert_eq!(
                get_ado_id_from_annotations(ann_old.as_array().unwrap()),
                123456
            );

            let ann_empty = json!([]);
            assert_eq!(
                get_ado_id_from_annotations(ann_empty.as_array().unwrap()),
                -1
            );
        }

        #[test]
        fn test_has_in_ado() {
            let task_with_tag = json!({
                "tags": ["devops", "emisor"]
            });
            assert!(has_in_ado(&task_with_tag));

            let task_with_ann = json!({
                "annotations": [{"description": "ADO ID: 2862025"}]
            });
            assert!(has_in_ado(&task_with_ann));

            let task_with_ann = json!({
                "annotations": [{"description": "ADO: 2862025"}]
            });
            assert!(has_in_ado(&task_with_ann));

            let task_without = json!({
                "tags": ["emisor"],
                "annotations": [{"description": "Some other annotation"}]
            });
            assert!(!has_in_ado(&task_without));
        }

        #[test]
        fn test_unlink_task_from_ado() {
            use super::unlink_task_from_ado;
            let mut task = json!({
                "description": "Test task",
                "tags": ["devops", "emisor", "other"],
                "annotations": [
                    {"entry": "20260314T025934Z", "description": "ADO ID: 12345"},
                    {"entry": "20260314T025935Z", "description": "ADO Link: https://example.com"},
                    {"entry": "20260314T025936Z", "description": "Keep this annotation"}
                ]
            });
            unlink_task_from_ado(&mut task);
            let tags = task["tags"].as_array().unwrap();
            assert!(!tags.contains(&json!("devops")));
            assert!(tags.contains(&json!("emisor")));

            let annotations = task["annotations"].as_array().unwrap();
            assert_eq!(annotations.len(), 1);
            assert_eq!(annotations[0]["description"], "Keep this annotation");
        }

        #[test]
        fn test_get_ado_id() {
            use super::get_ado_id;

            let task_uda_string = json!({
                "description": "Test UDA string",
                "ado_id": "12345"
            });
            assert_eq!(get_ado_id(&task_uda_string), 12345);

            let task_uda_num = json!({
                "description": "Test UDA numeric",
                "ado_id": 67890
            });
            assert_eq!(get_ado_id(&task_uda_num), 67890);

            let task_ann = json!({
                "description": "Test annotation fallback",
                "annotations": [{"description": "ADO ID: 13579"}]
            });
            assert_eq!(get_ado_id(&task_ann), 13579);
        }
    }
}

const EMPTY: &str = "";
/// Ejecuta el hook on-add leyendo de stdin y devolviendo la salida a stdout
pub fn on_add(raw_input: &str) -> crate::Result<String> {
    if raw_input.trim().is_empty() {
        return Ok(EMPTY.to_string());
    }

    use std::io::stdin;
    use task_hookrs::import::import;
    use task_hookrs::task::{TW26, Task};

    if let Ok(tasks) = import::<TW26, _>(stdin()) {
        for task in tasks {
            info!(
                "Task: {}, entered {:?} is {} -> {}",
                task.uuid(),
                task.entry(),
                task.status(),
                task.description()
            );
        }
    }

    let task: Value = serde_json::from_str(raw_input)?;
    info!("# ============================================");
    info!("{}", serde_json::to_string_pretty(&task)?);
    info!("# ============================================");

    let has_devops = if let Some(tags) = task.get("tags").and_then(|t| t.as_array()) {
        tags.iter().any(|t| t.as_str() == Some("devops"))
    } else {
        false
    };

    let already_has_ado = get_ado_id(&task) >= 0;

    if !has_devops || already_has_ado {
        info!("{}", serde_json::to_string(&task)?);
        return Ok(EMPTY.to_string());
    }

    let final_task = create_in_ado(task)?;
    let json = serde_json::to_string(&final_task)?;
    info!("{}", json);
    Ok(json)
}

/// Ejecuta el hook on-modify leyendo de stdin y devolviendo la salida a stdout
pub fn on_modify(raw_input: &str) -> crate::Result<String> {
    if raw_input.trim().is_empty() {
        return Ok(EMPTY.to_string());
    }

    let lines: Vec<&str> = raw_input.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() < 2 {
        if let Some(&last_line) = lines.last() {
            info!("{last_line}");
        }
        return Ok(EMPTY.to_string());
    }

    let original_task: Value = serde_json::from_str(lines[0])?;
    let modified_task: Value = serde_json::from_str(lines[1])?;

    info!("# ORIGINAL ==============================================");
    info!("{}", serde_json::to_string_pretty(&original_task)?);
    info!("# MODIFICADO ============================================");
    info!("{}", serde_json::to_string_pretty(&modified_task)?);
    info!("# =======================================================");

    let mut new_task = modified_task.clone();

    let orig_has_devops = has_in_ado(&original_task);
    let mod_has_devops = has_in_ado(&new_task);

    if mod_has_devops {
        info!("La tarea esta en la web de devops");

        if !orig_has_devops {
            info!("--- LOGIC 1: CREATE IN ADO ---");
            match create_in_ado(new_task.clone()) {
                Ok(t) => {
                    new_task = t;
                }
                Err(e) if e.to_string() == "ADO_WORKITEM_DELETED" => {
                    info!(
                        "ADVERTENCIA: El work item no existe en ADO. Desvinculando la tarea localmente..."
                    );
                    unlink_task_from_ado(&mut new_task);
                    info!("{}", serde_json::to_string(&new_task)?);
                    return Ok(EMPTY.to_string());
                }
                Err(e) => {
                    return Err(e);
                }
            }
        } else {
            // Ejecutamos el flujo de actualización
            let run_flow = |new_t: &Value| -> crate::Result<()> {
                update_in_ado(new_t, &original_task)?;

                // --- LOGIC 3: COMPLETE IN ADO ---
                let was_pending =
                    original_task.get("status").and_then(|s| s.as_str()) != Some("completed");
                let is_completed =
                    new_t.get("status").and_then(|s| s.as_str()) == Some("completed");
                if was_pending && is_completed {
                    complete_in_ado(new_t)?;
                }

                // --- LOGIC 4: STATE SYNC (IN PROGRESS / TO DO) ---
                let was_active = original_task.get("start").is_some();
                let is_active = new_t.get("start").is_some();
                let has_annotations = new_t.get("annotations").is_some();
                if has_annotations {
                    update_in_ado_status(new_t, was_active, is_active)?;
                }

                // --- LOGIC 5: ADD HISTORIC ANNOTATION FOR NEW ANNOTATIONS ---
                if new_t.get("annotations").is_some() {
                    update_in_ado_add_history(new_t, &original_task)?;
                }
                Ok(())
            };

            if let Err(e) = run_flow(&new_task) {
                if e.to_string() == "ADO_WORKITEM_DELETED" {
                    let empty_vec = Vec::new();
                    let annotations_array = original_task
                        .get("annotations")
                        .and_then(|a| a.as_array())
                        .unwrap_or(&empty_vec);
                    let old_id = get_ado_id_from_annotations(annotations_array);
                    info!(
                        "El work item {} no existe en ADO. Recreando la tarea en ADO...",
                        old_id
                    );

                    // 1. Limpiar las anotaciones antiguas de ADO para evitar duplicados
                    unlink_task_from_ado(&mut new_task);

                    // 2. Volver a agregar el tag 'devops' para que se cree en ADO
                    if let Some(tags) = new_task.get_mut("tags").and_then(|t| t.as_array_mut()) {
                        if !tags.iter().any(|t| t.as_str() == Some("devops")) {
                            tags.push(json!("devops"));
                        }
                    } else {
                        new_task["tags"] = json!(["devops"]);
                    }

                    // 3. Crear de nuevo en ADO (esto agregará las nuevas anotaciones de ID y link)
                    new_task = create_in_ado(new_task)?;
                } else {
                    return Err(e);
                }
            }
        }
    }

    let json = serde_json::to_string(&new_task)?;
    info!("{}", json);
    Ok(json)
}

/// Obtiene todos los IDs de ADO registrados en las tareas de Taskwarrior (incluyendo múltiples IDs por tarea)
pub fn get_taskwarrior_ado_ids() -> crate::Result<std::collections::HashSet<i64>> {
    let output = Command::new("task").arg("export").output()?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Failed to run task export: {err}").into());
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let tasks: Vec<Value> = serde_json::from_str(&json_str)?;
    let mut ado_ids = std::collections::HashSet::new();

    for task in tasks {
        if let Some(status) = task.get("status").and_then(|s| s.as_str()) {
            if status == "deleted" {
                continue;
            }
        }
        let id = get_ado_id(&task);
        if id >= 0 {
            ado_ids.insert(id);
        }
    }
    Ok(ado_ids)
}

/// Importa los work items de ADO faltantes en Taskwarrior como nuevas tareas (o unos específicos si se provee target_ids)
pub fn import_missing_tasks(target_ids: Option<Vec<i64>>) -> crate::Result<()> {
    use std::io::Write;

    let missing_ids = match target_ids {
        Some(ids) if !ids.is_empty() => ids,
        _ => {
            info!("Buscando tareas pendientes en Azure DevOps...");
            let ado_ids = crate::devops::get_active_workitem_ids()?;
            if ado_ids.is_empty() {
                info!("No hay tareas activas en Azure DevOps.");
                return Ok(());
            }

            let tw_ids = get_taskwarrior_ado_ids()?;
            let filtered: Vec<i64> = ado_ids
                .into_iter()
                .filter(|id| !tw_ids.contains(id))
                .collect();

            if filtered.is_empty() {
                info!("No hay tareas nuevas para importar. Todas ya están en Taskwarrior.");
                return Ok(());
            }
            filtered
        }
    };

    info!(
        "Importando {} tarea(s) desde Azure DevOps...",
        missing_ids.len()
    );

    let batch_res = crate::devops::get_workitems_batch(&missing_ids)?;
    let items = batch_res["value"]
        .as_array()
        .ok_or("No se pudo parsear el resultado de ADO")?;

    let mut tasks_to_import = Vec::new();
    let now_tw = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();

    for item in items {
        let id = item["id"].as_i64().ok_or("ID faltante en el work item")?;
        let fields = &item["fields"];

        let title = fields["System.Title"]
            .as_str()
            .unwrap_or("Sin título")
            .to_string();
        let project = "ttib".to_string(); // Importar siempre al proyecto "ttib"

        let mut tags = vec![json!("devops")];
        if let Some(tags_str) = fields.get("System.Tags").and_then(|t| t.as_str()) {
            for tag in tags_str.split(|c| c == ',' || c == ';') {
                let trimmed = tag.trim();
                let is_devops = trimmed.to_lowercase() == "devops";
                let is_kyndryl = trimmed.to_lowercase() == "kyndryl";
                if !trimmed.is_empty() && !is_devops && !is_kyndryl {
                    tags.push(json!(trimmed));
                }
            }
        }

        let mut task_json = json!({
            "description": title,
            "project": project,
            "tags": tags,
            "ado_id": id.to_string(),
            "annotations": [
                {
                    "entry": now_tw,
                    "description": format!("ADO ID: {id}")
                },
                {
                    "entry": now_tw,
                    "description": format!("ADO Link: https://dev.azure.com/{}/{}/_workitems/edit/{}", crate::devops::ORG, crate::devops::PROJECT, id)
                }
            ],
            "status": "pending"
        });

        if let Some(due_str) = fields
            .get("Microsoft.VSTS.Scheduling.DueDate")
            .and_then(|d| d.as_str())
        {
            if let Ok(parsed_date) = chrono::DateTime::parse_from_rfc3339(due_str) {
                let tw_due = parsed_date
                    .with_timezone(&chrono::Utc)
                    .format("%Y%m%dT%H%M%SZ")
                    .to_string();
                task_json
                    .as_object_mut()
                    .unwrap()
                    .insert("due".to_string(), json!(tw_due));
            }
        }

        tasks_to_import.push(task_json);
    }

    let import_json = serde_json::to_string(&tasks_to_import)?;

    let mut child = Command::new("task")
        .arg("import")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;

    {
        let stdin = child
            .stdin
            .as_mut()
            .ok_or("No se pudo abrir stdin de 'task import'")?;
        stdin.write_all(import_json.as_bytes())?;
    }

    let output = child.wait_with_output()?;
    if output.status.success() {
        let stdout_str = String::from_utf8_lossy(&output.stdout);
        info!("{stdout_str}");
        info!("Importación completada con éxito.");
    } else {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Error al ejecutar task import: {stderr_str}").into());
    }

    Ok(())
}

/// Regulariza todas las tareas de Taskwarrior:
/// Si una tarea tiene ID de ADO en las anotaciones pero no tiene el UDA 'ado_id', le agrega el UDA.
/// Si una tarea tiene el UDA 'ado_id' pero no tiene las anotaciones correspondientes de ADO, se las agrega.
pub fn regularize_tasks() -> crate::Result<()> {
    use std::io::Write;

    info!("Exportando tareas de Taskwarrior...");
    let output = Command::new("task").arg("export").output()?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Failed to run task export: {err}").into());
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let tasks: Vec<Value> = serde_json::from_str(&json_str)?;
    let mut modified_tasks = Vec::new();

    for mut task in tasks {
        let status = task.get("status").and_then(|s| s.as_str()).unwrap_or("");
        if status == "deleted" {
            continue;
        }

        // Obtener ID desde las anotaciones
        let ann_id = task
            .get("annotations")
            .and_then(|a| a.as_array())
            .map(|a| get_ado_id_from_annotations(a))
            .unwrap_or(-1);

        // Obtener ID desde el UDA 'ado_id' o 'ADO_ID'
        let mut uda_id = -1;
        if let Some(val) = task.get("ado_id").or_else(|| task.get("ADO_ID")) {
            if let Some(id) = val.as_i64() {
                uda_id = id;
            } else if let Some(id_str) = val.as_str() {
                if let Ok(id) = id_str.parse::<i64>() {
                    uda_id = id;
                }
            }
        }

        let mut modified = false;

        // Caso 1: Tiene ID en anotación pero no en UDA
        if ann_id >= 0 && uda_id < 0 {
            task["ado_id"] = json!(ann_id.to_string());
            modified = true;
            info!(
                "Tarea '{}': Agregando UDA 'ado_id' = {}",
                task["description"], ann_id
            );
        }

        // Caso 2: Tiene UDA pero no las anotaciones (o le faltan)
        let final_id = if uda_id >= 0 { uda_id } else { ann_id };
        if final_id >= 0 {
            // Verificar si tiene las anotaciones
            let has_id_ann = task
                .get("annotations")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter().any(|ann| {
                        ann.get("description")
                            .and_then(|d| d.as_str())
                            .map(|s| s.starts_with("ADO ID: ") || s.starts_with("ADO: "))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);

            if !has_id_ann {
                // Agregar anotaciones
                let ado_link = format!(
                    "https://dev.azure.com/{}/{}/_workitems/edit/{}",
                    crate::devops::ORG,
                    crate::devops::PROJECT,
                    final_id
                );
                add_annotations(&mut task, final_id, &ado_link);
                modified = true;
                info!(
                    "Tarea '{}': Agregando anotaciones de ADO para ID {}",
                    task["description"], final_id
                );
            }
        }

        if modified {
            modified_tasks.push(task);
        }
    }

    if modified_tasks.is_empty() {
        info!("Todas las tareas están correctamente regularizadas. No se requiere acción.");
        return Ok(());
    }

    info!(
        "Actualizando {} tarea(s) en Taskwarrior...",
        modified_tasks.len()
    );

    let mut child = Command::new("task")
        .arg("import")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        let json_input = serde_json::to_string(&modified_tasks)?;
        stdin.write_all(json_input.as_bytes())?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Error importando tareas regularizadas: {err}").into());
    }

    info!("Regularización completada exitosamente.");
    Ok(())
}

/// Valida si las tareas locales que tienen un ID de ADO siguen existiendo en la plataforma de Azure DevOps
pub fn validate_tasks_existence() -> crate::Result<()> {
    info!("Exportando tareas locales de Taskwarrior...");
    let output = Command::new("task").arg("export").output()?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Failed to run task export: {err}").into());
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let tasks: Vec<Value> = serde_json::from_str(&json_str)?;

    // Agrupar tareas por su ID de ADO (filtrando las eliminadas)
    let mut ado_to_tw: std::collections::HashMap<i64, Vec<Value>> =
        std::collections::HashMap::new();
    for task in &tasks {
        let status = task.get("status").and_then(|s| s.as_str()).unwrap_or("");
        if status != "pending" {
            continue;
        }
        let id = get_ado_id(task);
        if id >= 0 {
            ado_to_tw.entry(id).or_default().push(task.clone());
        }
    }

    if ado_to_tw.is_empty() {
        info!("No hay tareas activas en Taskwarrior vinculadas a Azure DevOps.");
        return Ok(());
    }

    let ado_ids: Vec<i64> = ado_to_tw.keys().cloned().collect();
    info!("Verificando {} tickets en Azure DevOps...", ado_ids.len());

    let batch_res = crate::devops::get_workitems_batch(&ado_ids)?;
    let items = batch_res["value"]
        .as_array()
        .ok_or("No se pudo parsear el resultado de ADO")?;

    let mut existing_ids = std::collections::HashSet::new();
    for item in items {
        if let Some(id) = item["id"].as_i64() {
            existing_ids.insert(id);
        }
    }

    let mut missing_tasks = Vec::new();
    for id in &ado_ids {
        if !existing_ids.contains(id) {
            if let Some(tw_tasks) = ado_to_tw.get(id) {
                for t in tw_tasks {
                    missing_tasks.push((id, t.clone()));
                }
            }
        }
    }

    if missing_tasks.is_empty() {
        info!("✓ Éxito: Todos los tickets vinculados existen en Azure DevOps.");
        return Ok(());
    }

    info!(
        "\n¡Atención! Se encontraron {} tareas cuyos tickets en ADO han sido eliminados o no existen:",
        missing_tasks.len()
    );
    info!("| ID de ADO | ID local | Estado | Descripción |");
    info!("|-----------|----------|--------|-------------|");
    for (ado_id, task) in missing_tasks {
        let local_id = task.get("id").and_then(|id| id.as_i64()).unwrap_or(0);
        let status = task.get("status").and_then(|s| s.as_str()).unwrap_or("");
        let desc = task
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        info!(
            "| {:<9} | {:<8} | {:<6} | {:<50} |",
            ado_id, local_id, status, desc
        );
    }
    info!(
        "\nNota: Si editas cualquiera de estas tareas locales, el hook 'on-modify' detectará que no existen en ADO y las volverá a crear automáticamente."
    );
    Ok(())
}

/// Reenvía/recrea las tareas especificadas en Azure DevOps y actualiza sus anotaciones y UDA localmente
pub fn resend_tasks_to_ado(identifiers: Vec<String>) -> crate::Result<()> {
    use std::io::Write;

    if identifiers.is_empty() {
        return Err("Debes proporcionar al menos un ID local, UUID o ID de ADO.".into());
    }

    info!("Exportando tareas seleccionadas desde Taskwarrior...");
    let mut cmd = Command::new("task");
    for id in &identifiers {
        cmd.arg(id);
    }
    cmd.arg("export");
    let output = cmd.output()?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Error exportando tareas: {err}").into());
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let tasks: Vec<Value> = serde_json::from_str(&json_str)?;

    if tasks.is_empty() {
        info!("No se encontraron tareas en Taskwarrior con los identificadores proporcionados.");
        return Ok(());
    }

    let mut updated_tasks = Vec::new();

    // Extraer todos los IDs de ADO de las tareas para verificar si ya existen en ADO
    let mut ado_ids = Vec::new();
    for task in &tasks {
        let ado_id = get_ado_id(task);
        if ado_id >= 0 {
            ado_ids.push(ado_id);
        }
    }

    // Verificar cuáles de estos IDs realmente existen en ADO
    let mut existing_ado_ids = std::collections::HashSet::new();
    if !ado_ids.is_empty() {
        if let Ok(batch_res) = crate::devops::get_workitems_batch(&ado_ids) {
            if let Some(items) = batch_res["value"].as_array() {
                for item in items {
                    if let Some(id) = item["id"].as_i64() {
                        existing_ado_ids.insert(id);
                    }
                }
            }
        }
    }

    for mut task in tasks {
        let desc = task
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        let local_id = task.get("id").and_then(|id| id.as_i64()).unwrap_or(0);
        let current_ado_id = get_ado_id(&task);

        // Si ya tiene un ID de ADO y este ID existe en ADO, no volver a crearlo
        if current_ado_id >= 0 && existing_ado_ids.contains(&current_ado_id) {
            info!(
                "✓ Tarea ID {local_id} ya existe en ADO con el ID {current_ado_id}. Se omite la recreación."
            );
            continue;
        }

        info!("Reenviando tarea local ID {local_id} ('{desc}') a ADO...");

        // Desvincular de ADO actual
        unlink_task_from_ado(&mut task);

        // Volver a agregar el tag 'devops' para que sepa que está vinculada a ADO
        if let Some(tags) = task.get_mut("tags").and_then(|t| t.as_array_mut()) {
            if !tags.iter().any(|t| t.as_str() == Some("devops")) {
                tags.push(json!("devops"));
            }
        } else {
            task["tags"] = json!(["devops"]);
        }

        // Volver a crearla en ADO
        match create_in_ado(task) {
            Ok(new_task) => {
                let new_id = get_ado_id(&new_task);
                info!("✓ Tarea ID {local_id} recreada exitosamente en ADO con el ID: {new_id}");
                updated_tasks.push(new_task);
            }
            Err(err) => {
                info!("✗ Error recreando tarea ID {local_id} en ADO: {err}");
            }
        }
    }

    if !updated_tasks.is_empty() {
        info!(
            "Guardando cambios de {} tarea(s) en Taskwarrior...",
            updated_tasks.len()
        );
        let mut child = Command::new("task")
            .arg("import")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            let json_input = serde_json::to_string(&updated_tasks)?;
            stdin.write_all(json_input.as_bytes())?;
        }

        let output = child.wait_with_output()?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Error importando tareas en Taskwarrior: {err}").into());
        }
        info!("Todas las tareas seleccionadas fueron procesadas y actualizadas en Taskwarrior.");
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_get_taskwarrior_ado_ids() {
        let result = get_taskwarrior_ado_ids();
        assert!(result.is_ok());
    }

    // FIXME: ESTO HACE CAMBIOS EN ADO
    #[ignore]
    #[test]
    fn test_on_add_with_existing_ado_id() {
        let task = json!({
            "description": "Test already imported task",
            "tags": ["devops"],
            "annotations": [
                {"entry": "20260314T025934Z", "description": "ADO ID: 2862025"}
            ],
            "status": "pending"
        });
        let raw_input = serde_json::to_string(&task).unwrap();
        let result = on_add(&raw_input);
        assert!(result.is_ok());
    }
}
