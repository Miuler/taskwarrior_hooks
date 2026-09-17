// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

use log::{debug, info};
use reqwest::Method;
use serde_json::{Value, json};

pub const ORG: &str = "Kyndryl";
pub const PROJECT: &str = "BCP%20AS-41%20Transformation%20Mainframe";

/// Envía una petición y devuelve (status, body como JSON).
fn send(
    method: Method,
    url: &str,
    content_type: &str,
    body: String,
) -> crate::Result<(u16, Value)> {
    debug!("HTTP {} {}", method, url);
    let auth_val = std::env::var("AZURE_DEVOPS_PAT")
        .or_else(|_| std::env::var("ADO_PAT"))
        .map_err(|_| {
            "Falta el PAT de Azure DevOps: define la variable de entorno AZURE_DEVOPS_PAT (o ADO_PAT)."
        })?;
    if auth_val.trim().is_empty() {
        return Err(
            "La variable de entorno AZURE_DEVOPS_PAT / ADO_PAT está vacía.".into(),
        );
    }

    let mut req = reqwest::blocking::Client::new()
        .request(method, url)
        .header("Content-Type", content_type);

    if auth_val.starts_with("Basic ") {
        req = req.header("Authorization", auth_val);
    } else {
        req = req.basic_auth("", Some(auth_val));
    }

    let res = req.body(body).send()?;
    let status = res.status().as_u16();
    let text = res.text()?;
    debug!("HTTP status: {}, response: {}", status, text);

    if status == 401 || status == 203 || text.contains("Azure DevOps Services | Sign In") {
        return Err("Error de autenticación (status 401/203): Falta iniciar sesión o credenciales inválidas/expiradas en Azure DevOps.".into());
    }
    if text.trim_start().starts_with("<!DOCTYPE html") || text.trim_start().starts_with("<html") {
        return Err("Error de autenticación: Azure DevOps devolvió una página HTML de inicio de sesión en lugar de datos JSON. Verifica tu PAT / credenciales.".into());
    }

    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok((status, body))
}

fn check_ado_error_response(status: u16, body: &Value) -> Result<(), String> {
    if status == 401 || status == 203 {
        return Err("Error de autenticación (status 401/203): Falta iniciar sesión o credenciales inválidas/expiradas en Azure DevOps.".to_string());
    }
    if status == 404 {
        return Err("ADO_WORKITEM_DELETED".to_string());
    }
    if let Some(msg) = body.get("message").and_then(|m| m.as_str()) {
        if msg.contains("does not exist") || msg.contains("TF401232") {
            return Err("ADO_WORKITEM_DELETED".to_string());
        }
    }
    if let Some(type_key) = body.get("typeKey").and_then(|t| t.as_str()) {
        if type_key == "WorkItemUnauthorizedAccessException" {
            return Err("ADO_WORKITEM_DELETED".to_string());
        }
        if type_key == "RuleValidationException" {
            let msg = body
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Error de validación de regla desconocido");
            return Err(format!("Regla de ADO no cumplida: {}", msg));
        }
    }

    // 3. Cualquier otro error HTTP no exitoso
    if status < 200 || status >= 300 {
        let msg = body
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("Sin mensaje");
        return Err(format!("Error HTTP {} de ADO: {}", status, msg));
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// lsdevops
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
struct WorkItem {
    id: i64,
    r#type: String,
    state: String,
    assigned_to: String,
    tags: String,
    created_date: String,
    changed_date: String,
    title: String,
    link: String,
    history: String,
}

impl WorkItem {
    fn pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("ID", self.id.to_string()),
            ("Type", self.r#type.clone()),
            ("State", self.state.clone()),
            ("AssignedTo", self.assigned_to.clone()),
            ("Tags", self.tags.clone()),
            ("CreatedDate", self.created_date.clone()),
            ("ChangedDate", self.changed_date.clone()),
            ("Title", self.title.clone()),
            ("Link", self.link.clone()),
            ("History", self.history.clone()),
        ]
    }
}

pub fn lsdevops(
    id: Option<i64>,
    long: bool,
    transposed: bool,
    exclude_tw: bool,
    json: bool,
    verbose: bool,
) -> crate::Result<()> {
    match id {
        Some(id) => {
            if exclude_tw {
                let tw_ids = crate::taskwarrior_hooks::get_taskwarrior_ado_ids()?;
                if tw_ids.contains(&id) {
                    info!("Work item {id} ya está en Taskwarrior (excluido).");
                    return Ok(());
                }
            }
            lsdevops_by_id(&[id], true, true, json, verbose)
        }
        None => lsdevops_all(long, transposed, exclude_tw, json, verbose),
    }
}

pub fn get_active_workitem_ids() -> crate::Result<Vec<i64>> {
    let query_url = format!("https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/wiql?api-version=7.1");

    let wiql = "SELECT [System.Id] FROM WorkItems \
        WHERE [System.State] <> 'Closed' \
        AND [System.State] <> 'Cancelled' \
        AND [System.State] <> 'Removed' \
        AND [System.State] <> 'Done' \
        AND ([System.AssignedTo] = @me OR [System.ChangedBy] = @me OR [System.CreatedBy] = @me) \
        ORDER BY [System.ChangedDate] DESC";

    let (status, res) = send(
        Method::POST,
        &query_url,
        "application/json",
        json!({ "query": wiql }).to_string(),
    )?;
    debug!("status: {}", status);
    let ids: Vec<i64> = res["workItems"]
        .as_array()
        .map(|items| items.iter().filter_map(|wi| wi["id"].as_i64()).collect())
        .unwrap_or_default();
    Ok(ids)
}

pub fn get_workitems_batch(ids: &[i64]) -> crate::Result<Value> {
    let items_url = format!("https://dev.azure.com/{ORG}/_apis/wit/workitemsbatch?api-version=7.1");

    let body = json!({
        "ids": ids,
        "fields": [
            "System.Id", "System.Title", "System.Tags", "System.TeamProject",
            "Microsoft.VSTS.Scheduling.DueDate"
        ],
        "errorPolicy": "Omit"
    });
    let (_, items_res) = send(
        Method::POST,
        &items_url,
        "application/json",
        body.to_string(),
    )?;
    Ok(items_res)
}

pub fn lsdevops_all(
    long: bool,
    transposed: bool,
    exclude_tw: bool,
    json: bool,
    verbose: bool,
) -> crate::Result<()> {
    let mut ids = get_active_workitem_ids()?;

    if exclude_tw {
        let tw_ids = crate::taskwarrior_hooks::get_taskwarrior_ado_ids()?;
        ids.retain(|id| !tw_ids.contains(id));
    }

    if !ids.is_empty() {
        lsdevops_by_id(&ids, transposed, long, json, verbose)?;
    } else {
        info!("No active work items found");
    }
    Ok(())
}

pub fn lsdevops_by_id(
    ids: &[i64],
    transposed: bool,
    long: bool,
    json: bool,
    verbose: bool,
) -> crate::Result<()> {
    let items_url = format!("https://dev.azure.com/{ORG}/_apis/wit/workitemsbatch?api-version=7.1");

    let body = json!({
        "ids": ids,
        "fields": [
            "System.Id", "System.WorkItemType", "System.AssignedTo", "System.Title",
            "System.State", "System.Tags", "System.History", "System.ChangedDate",
            "System.CreatedDate"
        ]
    });
    let (_, items_res) = send(
        Method::POST,
        &items_url,
        "application/json",
        body.to_string(),
    )?;
    if verbose {
        info!("response: {items_res}");
    }

    let full_data: Vec<WorkItem> = items_res["value"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let id = item["id"].as_i64().unwrap_or_default();
                    let f = &item["fields"];
                    WorkItem {
                        id,
                        r#type: str_of(&f["System.WorkItemType"]),
                        state: str_of(&f["System.State"]),
                        assigned_to: str_of(&f["System.AssignedTo"]["displayName"]),
                        tags: str_of(&f["System.Tags"]),
                        created_date: format_date(&f["System.CreatedDate"]),
                        changed_date: format_date(&f["System.ChangedDate"]),
                        title: str_of(&f["System.Title"]),
                        link: format!("https://dev.azure.com/{ORG}/{PROJECT}/_workitems/edit/{id}"),
                        history: strip_html(&str_of(&f["System.History"])),
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    if json {
        println!("{}", serde_json::to_string(&full_data)?);
        return Ok(());
    }

    // Si solo hay un id: detalle completo transpuesto
    if ids.len() == 1 {
        for item in &full_data {
            print_transposed(&item.pairs());
        }
        return Ok(());
    }

    if transposed {
        for item in &full_data {
            print_transposed(&item.pairs());
            println!();
        }
        return Ok(());
    }

    let columns: &[&str] = if long {
        &[
            "ID",
            "Type",
            "State",
            "AssignedTo",
            "Tags",
            "CreatedDate",
            "ChangedDate",
            "Title",
            "Link",
            "History",
        ]
    } else {
        &[
            "ID",
            "State",
            "CreatedDate",
            "AssignedTo",
            "Title",
            "Type",
            "Tags",
        ]
    };
    let rows: Vec<Vec<String>> = full_data
        .iter()
        .map(|item| {
            let pairs = item.pairs();
            columns
                .iter()
                .map(|col| {
                    pairs
                        .iter()
                        .find(|(k, _)| k == col)
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();
    print_table(columns, &rows);
    Ok(())
}

// ---------------------------------------------------------------------------
// newdevops
// ---------------------------------------------------------------------------

pub fn newdevops(
    titulo: &str,
    descripcion: &str,
    asignado: &str,
    tags: &str,
    due_date: &str,
    rel_ids: &[String],
    verbose: bool,
) -> crate::Result<Value> {
    let url =
        format!("https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/workitems/$Task?api-version=7.1");

    let mut body = vec![
        json!({"op": "add", "path": "/fields/System.Title", "value": titulo}),
        json!({"op": "add", "path": "/fields/System.Description", "value": descripcion}),
        json!({"op": "add", "path": "/fields/System.AssignedTo", "value": asignado}),
    ];

    // Si pasaste IDs de relación, los agregamos como Parent (Hierarchy-Reverse)
    for rel_id in rel_ids {
        body.push(json!({
            "op": "add",
            "path": "/relations/-",
            "value": {
                "rel": "System.LinkTypes.Hierarchy-Reverse",
                "url": format!("https://dev.azure.com/{ORG}/_apis/wit/workItems/{rel_id}"),
                "attributes": { "comment": "Vínculo creado automáticamente desde Taskwarrior" }
            }
        }));
    }

    if !tags.is_empty() {
        body.push(json!({"op": "add", "path": "/fields/System.Tags", "value": tags}));
    }
    if !due_date.is_empty() {
        body.push(json!({"op": "add", "path": "/fields/Microsoft.VSTS.Scheduling.DueDate", "value": due_date}));
    }

    // Diagnóstico por stderr para no corromper el stdout que consume Taskwarrior
    if verbose {
        info!("Creando tarea: {titulo} y asignando a {asignado}...");
    }
    info!("body: {:?}", body);

    let (status, res) = send(
        Method::POST,
        &url,
        "application/json-patch+json",
        Value::Array(body.clone()).to_string(),
    )?;

    let res = if status < 200 || status >= 300 {
        if !rel_ids.is_empty() {
            info!(
                "Warning: Failed to create task with relations (status {}). Retrying without relations...",
                status
            );
            body.retain(|item| item.get("path").and_then(|p| p.as_str()) != Some("/relations/-"));
            let (status_no_rel, res_no_rel) = send(
                Method::POST,
                &url,
                "application/json-patch+json",
                Value::Array(body).to_string(),
            )?;
            if status_no_rel < 200 || status_no_rel >= 300 {
                return Err(format!(
                    "Failed to create task: status {} response {}",
                    status_no_rel, res_no_rel
                )
                .into());
            }
            res_no_rel
        } else {
            return Err(
                format!("Failed to create task: status {} response {}", status, res).into(),
            );
        }
    } else {
        res
    };
    if verbose {
        info!("response: {res}");
    }

    let summary = json!({
        "ID": res["id"],
        "Title": res["fields"]["System.Title"],
        "AssignedTo": res["fields"]["System.AssignedTo"]["displayName"],
        "State": res["fields"]["System.State"],
        "Link": format!("https://dev.azure.com/{ORG}/{PROJECT}/_workitems/edit/{}", res["id"]),
        "ApiUrl": res["url"],
    });
    Ok(summary)
}

// ---------------------------------------------------------------------------
// updatestatedevops
// ---------------------------------------------------------------------------

pub fn updatestatedevops(id: i64, estado: &str) -> crate::Result<Value> {
    let url =
        format!("https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/workitems/{id}?api-version=7.1");

    let body = json!([{"op": "add", "path": "/fields/System.State", "value": estado}]);

    info!("Actualizando ADO ID {id} al estado: {estado}...");

    let (status, res) = send(
        Method::PATCH,
        &url,
        "application/json-patch+json",
        body.to_string(),
    )?;
    info!("response: {res}");

    if let Err(e) = check_ado_error_response(status, &res) {
        if estado == "Done" {
            let get_url = format!(
                "https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/workitems/{id}?api-version=7.1"
            );
            if let Ok((get_status, get_res)) =
                send(Method::GET, &get_url, "application/json", String::new())
            {
                if check_ado_error_response(get_status, &get_res).is_ok() {
                    if let Some(current_state) = get_res["fields"]["System.State"].as_str() {
                        let final_states = ["Closed"];
                        if final_states.contains(&current_state) {
                            info!(
                                "ADO ID {id} ya está en un estado final ({current_state}). Omitiendo error de actualización."
                            );
                            let summary = json!({"ID": id, "State": current_state});
                            return Ok(summary);
                        }
                    }
                }
            }
        }
        return Err(e.into());
    }

    let summary = json!({"ID": res["id"], "State": res["fields"]["System.State"]});
    Ok(summary)
}

// ---------------------------------------------------------------------------
// updatedevops
// ---------------------------------------------------------------------------

pub fn updatedevops(
    id: i64,
    titulo: &str,
    descripcion: &str,
    tags: &str,
    due_date: &str,
    related_ids: &[String],
) -> crate::Result<Value> {
    let url =
        format!("https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/workitems/{id}?api-version=7.1");

    let mut body = vec![
        json!({"op": "add", "path": "/fields/System.Title", "value": titulo}),
        json!({"op": "add", "path": "/fields/System.Description", "value": descripcion}),
    ];
    if !tags.is_empty() {
        body.push(json!({"op": "add", "path": "/fields/System.Tags", "value": tags}));
    }
    if !due_date.is_empty() {
        body.push(json!({"op": "add", "path": "/fields/Microsoft.VSTS.Scheduling.DueDate", "value": due_date}));
    }

    for related_id in related_ids {
        body.push(json!({
            "op": "add",
            "path": "/relations/-",
            "value": {
                // "rel": "System.LinkTypes.Related",
                "rel": "System.LinkTypes.Dependency-Reverse",
                "url": format!("https://dev.azure.com/{ORG}/_apis/wit/workItems/{related_id}"),
                "attributes": { "comment": "Vínculo creado automáticamente desde Taskwarrior" }
            }
        }));
    }

    info!("Actualizando ADO ID {id} con la nueva descripción y datos...");
    info!("body: {:?}", body);

    let (status, res) = send(
        Method::PATCH,
        &url,
        "application/json-patch+json",
        Value::Array(body).to_string(),
    )?;
    info!("response: {res}");

    if let Err(e) = check_ado_error_response(status, &res) {
        return Err(e.into());
    }

    let summary = json!({
        "ID": res["id"],
        "Title": res["fields"]["System.Title"],
        "State": res["fields"]["System.State"],
    });
    Ok(summary)
}

// ---------------------------------------------------------------------------
// addhistorydevops
// ---------------------------------------------------------------------------

pub fn addhistorydevops(id: i64, history: &str) -> crate::Result<Value> {
    let url = format!(
        "https://dev.azure.com/{ORG}/{PROJECT}/_apis/wit/workItems/{id}/comments?api-version=7.1-preview.3"
    );
    let json_body = json!({"text": history}).to_string();

    info!("url: {url}");
    info!("json_body: {json_body}");

    let (status, res) = send(Method::POST, &url, "application/json", json_body)?;
    info!("response: {res}");

    if let Err(e) = check_ado_error_response(status, &res) {
        return Err(e.into());
    }

    let summary = json!({"ID": id, "Comment": history, "Status": status});
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// Formatea una fecha ISO de ADO como '%Y-%m-%d'
fn format_date(v: &Value) -> String {
    v.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Elimina etiquetas HTML (equivalente a `str replace -a -r '<[^>]+>' ''`)
fn strip_html(input: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn print_transposed(pairs: &[(&'static str, String)]) {
    let width = pairs.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    for (key, value) in pairs {
        println!("{key:<width$} | {value}");
    }
}

fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let line = |cells: Vec<String>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, w)| {
                format!(
                    "{cell:<width$}",
                    width = w + cell.len() - cell.chars().count()
                )
            })
            .collect();
        println!("| {} |", padded.join(" | "));
    };

    line(headers.iter().map(|h| h.to_string()).collect());
    let separator: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    println!("|-{}-|", separator.join("-|-"));
    for row in rows {
        line(row.clone());
    }
}
