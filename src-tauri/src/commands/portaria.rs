//! Administração da Portaria Digital (PR 4).
use super::auth::{require_active_session_company_id, require_sensitive_access};
use crate::db::get_pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;

fn conferir_empresa(solicitada: i32, ativa: i32) -> Result<(), String> {
    if solicitada != ativa {
        Err("A empresa solicitada não corresponde à empresa da sessão.".into())
    } else {
        Ok(())
    }
}

fn erro_portaria(e: sqlx::Error) -> String {
    let msg = super::operator_errors::mapear_erro_sql(e);
    if msg.contains("PORTARIA_NUMERO_DO_ENVIO_CENTRAL") || msg.contains("uq_portaria_config_numero")
    {
        "Este número já está configurado no envio central ou em outra portaria.".into()
    } else if msg.contains("PORTARIA_HORARIO_INVALIDO") {
        "O horário informado é inválido.".into()
    } else if msg.contains("PORTARIA_FUSO_INVALIDO") {
        "O fuso horário informado é inválido.".into()
    } else {
        msg
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortariaConfig {
    pub empresa_id: i32,
    pub phone_number_id: String,
    pub waba_id: Option<String>,
    pub flow_id: Option<String>,
    pub ativa: bool,
    pub modo_observacao: bool,
    pub fuso: String,
    pub horario: Value,
    pub feriados: Vec<String>,
    pub atraso_primeira_resposta_s: i32,
    pub sessao_expira_horas: i32,
    pub lembrete_apos_min: i32,
    pub retencao_meses: i32,
    pub criado_em: String,
    pub atualizado_em: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortariaConfigInput {
    pub empresa_id: i32,
    pub phone_number_id: String,
    pub waba_id: Option<String>,
    pub flow_id: Option<String>,
    pub ativa: bool,
    pub modo_observacao: bool,
    pub fuso: String,
    pub horario: Value,
    pub feriados: Vec<String>,
    pub atraso_primeira_resposta_s: i32,
    pub sessao_expira_horas: i32,
    pub lembrete_apos_min: i32,
    pub retencao_meses: i32,
}
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortariaAssunto {
    pub id: i32,
    pub empresa_id: i32,
    pub codigo: String,
    pub rotulo: String,
    pub descricao: Option<String>,
    pub responsaveis: Vec<String>,
    pub ordem: i32,
    pub ativo: bool,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortariaAssuntoInput {
    pub empresa_id: i32,
    pub codigo: String,
    pub rotulo: String,
    pub descricao: Option<String>,
    pub responsaveis: Vec<String>,
    pub ordem: i32,
    pub ativo: bool,
}
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortariaConcorrente {
    pub id: i32,
    pub empresa_id: i32,
    pub cnpj: String,
    pub nome: Option<String>,
    pub observacao: Option<String>,
    pub criado_em: String,
}
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortariaContato {
    pub id: i64,
    pub empresa_id: i32,
    pub cnpj: Option<String>,
    pub razao_social: Option<String>,
    pub nome_fantasia: Option<String>,
    pub situacao_cnpj: Option<String>,
    pub nome_contato: Option<String>,
    pub whatsapp_contato: Option<String>,
    pub marcacoes: Vec<String>,
    pub verificado_em: Option<String>,
    pub criado_em: String,
    pub atualizado_em: String,
}
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortariaSessaoResumo {
    pub id: i64,
    pub empresa_id: i32,
    pub protocolo: String,
    pub estado: String,
    pub telefone_wa: Option<String>,
    pub nome_perfil: Option<String>,
    pub cnpj: Option<String>,
    pub razao_social: Option<String>,
    pub nome_contato: Option<String>,
    pub whatsapp_contato: Option<String>,
    pub situacao_cnpj: Option<String>,
    pub assunto_codigo: Option<String>,
    pub responsaveis: Option<Vec<String>>,
    pub marcacoes: Vec<String>,
    pub reconhecido_autoos: bool,
    pub ultima_entrada_em: String,
    pub encaminhada_em: Option<String>,
    pub pendentes: i64,
}

#[tauri::command]
pub async fn portaria_obter_config(empresa_id: i32) -> Result<Option<PortariaConfig>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query_as("SELECT empresa_id,phone_number_id,waba_id,flow_id,ativa,modo_observacao,fuso,horario,ARRAY(SELECT to_char(f,'YYYY-MM-DD') FROM unnest(portaria_config.feriados) f) as feriados,atraso_primeira_resposta_s,sessao_expira_horas,lembrete_apos_min,retencao_meses,criado_em::text,atualizado_em::text FROM portaria_config WHERE empresa_id=$1").fetch_optional(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_salvar_config(input: PortariaConfigInput) -> Result<PortariaConfig, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(input.empresa_id, a)?;
    sqlx::query("INSERT INTO portaria_config(empresa_id,phone_number_id,waba_id,flow_id,ativa,modo_observacao,fuso,horario,feriados,atraso_primeira_resposta_s,sessao_expira_horas,lembrete_apos_min,retencao_meses) VALUES($1,$2,$3,$4,$5,$6,$7,$8,ARRAY(SELECT d::date FROM unnest($9::text[]) d),$10,$11,$12,$13) ON CONFLICT(empresa_id) DO UPDATE SET phone_number_id=excluded.phone_number_id,waba_id=excluded.waba_id,flow_id=excluded.flow_id,ativa=excluded.ativa,modo_observacao=excluded.modo_observacao,fuso=excluded.fuso,horario=excluded.horario,feriados=excluded.feriados,atraso_primeira_resposta_s=excluded.atraso_primeira_resposta_s,sessao_expira_horas=excluded.sessao_expira_horas,lembrete_apos_min=excluded.lembrete_apos_min,retencao_meses=excluded.retencao_meses,atualizado_em=now()").bind(a).bind(&input.phone_number_id).bind(&input.waba_id).bind(&input.flow_id).bind(input.ativa).bind(input.modo_observacao).bind(&input.fuso).bind(&input.horario).bind(&input.feriados).bind(input.atraso_primeira_resposta_s).bind(input.sessao_expira_horas).bind(input.lembrete_apos_min).bind(input.retencao_meses).execute(&p).await.map_err(erro_portaria)?;
    portaria_obter_config(a)
        .await?
        .ok_or("Não foi possível carregar a configuração salva.".into())
}

#[tauri::command]
pub async fn portaria_listar_sessoes(
    empresa_id: i32,
    estado_filtro: Option<String>,
    busca: Option<String>,
    limite: Option<i64>,
) -> Result<Vec<PortariaSessaoResumo>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    let n = limite.unwrap_or(100).clamp(1, 300);
    sqlx::query_as("SELECT s.id,s.empresa_id,s.protocolo,s.estado,s.telefone_wa,s.nome_perfil,c.cnpj,c.razao_social,c.nome_contato,c.whatsapp_contato,c.situacao_cnpj,s.assunto_codigo,s.responsaveis,s.marcacoes,s.reconhecido_autoos,s.ultima_entrada_em::text,s.encaminhada_em::text,(SELECT count(*) FROM portaria_acoes ac WHERE ac.sessao_id=s.id AND ac.estado IN ('PENDENTE','ENVIANDO')) AS pendentes FROM portaria_sessoes s LEFT JOIN portaria_contatos c ON c.id=s.contato_id AND c.empresa_id=s.empresa_id WHERE s.empresa_id=$1 AND ($2::text IS NULL OR s.estado=$2) AND ($3::text IS NULL OR concat_ws(' ',s.protocolo,s.telefone_wa,s.nome_perfil,c.cnpj,c.razao_social,c.nome_contato) ILIKE '%'||$3||'%') ORDER BY s.ultima_entrada_em DESC LIMIT $4").bind(a).bind(estado_filtro).bind(busca.map(|v|v.trim().to_string()).filter(|v|!v.is_empty())).bind(n).fetch_all(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_encerrar_atendimento(
    empresa_id: i32,
    sessao_id: i64,
    profile_id: i32,
) -> Result<String, String> {
    let perfil = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    if perfil.id != profile_id {
        return Err("O perfil informado não corresponde à sessão.".into());
    }
    sqlx::query_scalar("SELECT public.portaria_encerrar_sessao($1,$2,$3)")
        .bind(a)
        .bind(sessao_id)
        .bind(profile_id)
        .fetch_one(&p)
        .await
        .map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_listar_assuntos(empresa_id: i32) -> Result<Vec<PortariaAssunto>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query_as("SELECT id,empresa_id,codigo,rotulo,descricao,responsaveis,ordem,ativo FROM portaria_assuntos WHERE empresa_id=$1 ORDER BY ordem,codigo").bind(a).fetch_all(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_salvar_assunto(
    input: PortariaAssuntoInput,
) -> Result<PortariaAssunto, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(input.empresa_id, a)?;
    sqlx::query_as("INSERT INTO portaria_assuntos(empresa_id,codigo,rotulo,descricao,responsaveis,ordem,ativo) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(empresa_id,codigo) DO UPDATE SET rotulo=excluded.rotulo,descricao=excluded.descricao,responsaveis=excluded.responsaveis,ordem=excluded.ordem,ativo=excluded.ativo,atualizado_em=now() RETURNING id,empresa_id,codigo,rotulo,descricao,responsaveis,ordem,ativo").bind(a).bind(input.codigo).bind(input.rotulo.trim()).bind(input.descricao).bind(input.responsaveis).bind(input.ordem).bind(input.ativo).fetch_one(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_listar_concorrentes(
    empresa_id: i32,
) -> Result<Vec<PortariaConcorrente>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query_as("SELECT id,empresa_id,cnpj,nome,observacao,criado_em::text FROM portaria_concorrentes WHERE empresa_id=$1 ORDER BY nome,cnpj").bind(a).fetch_all(&p).await.map_err(erro_portaria)
}
fn validar_cnpj(s: &str) -> Option<String> {
    let d: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() != 14 || d.chars().all(|c| c == d.chars().next().unwrap_or('0')) {
        return None;
    }
    let dig = |slice: &str, pesos: &[u32]| {
        let soma: u32 = slice
            .bytes()
            .zip(pesos)
            .map(|(c, p)| (c - b'0') as u32 * p)
            .sum();
        let r = soma % 11;
        if r < 2 {
            0
        } else {
            11 - r
        }
    };
    let p1 = [5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    let p2 = [6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    if dig(&d[..12], &p1).to_string() != d[12..13] || dig(&d[..13], &p2).to_string() != d[13..] {
        None
    } else {
        Some(d)
    }
}
#[tauri::command]
pub async fn portaria_adicionar_concorrente(
    empresa_id: i32,
    cnpj: String,
    nome: Option<String>,
    observacao: Option<String>,
    profile_id: i32,
) -> Result<PortariaConcorrente, String> {
    let perfil = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    if perfil.id != profile_id {
        return Err("O perfil informado não corresponde à sessão.".into());
    }
    let c = validar_cnpj(&cnpj).ok_or("Informe um CNPJ válido.")?;
    sqlx::query_as("INSERT INTO portaria_concorrentes(empresa_id,cnpj,nome,observacao,criado_por_profile_id) VALUES($1,$2,$3,$4,$5) RETURNING id,empresa_id,cnpj,nome,observacao,criado_em::text").bind(a).bind(c).bind(nome).bind(observacao).bind(profile_id).fetch_one(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_remover_concorrente(empresa_id: i32, id: i32) -> Result<(), String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query("DELETE FROM portaria_concorrentes WHERE id=$1 AND empresa_id=$2")
        .bind(id)
        .bind(a)
        .execute(&p)
        .await
        .map_err(erro_portaria)?;
    Ok(())
}
#[tauri::command]
pub async fn portaria_listar_contatos(
    empresa_id: i32,
    busca: Option<String>,
    limite: Option<i64>,
) -> Result<Vec<PortariaContato>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query_as("SELECT id,empresa_id,cnpj,razao_social,nome_fantasia,situacao_cnpj,nome_contato,whatsapp_contato,marcacoes,verificado_em::text,criado_em::text,atualizado_em::text FROM portaria_contatos WHERE empresa_id=$1 AND ($2::text IS NULL OR concat_ws(' ',cnpj,razao_social,nome_fantasia,nome_contato,whatsapp_contato) ILIKE '%'||$2||'%') ORDER BY atualizado_em DESC LIMIT $3").bind(a).bind(busca.map(|v|v.trim().to_string()).filter(|v|!v.is_empty())).bind(limite.unwrap_or(100).clamp(1,300)).fetch_all(&p).await.map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_excluir_contato(empresa_id: i32, contato_id: i64) -> Result<(), String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query("DELETE FROM portaria_contatos WHERE id=$1 AND empresa_id=$2")
        .bind(contato_id)
        .bind(a)
        .execute(&p)
        .await
        .map_err(erro_portaria)?;
    Ok(())
}
