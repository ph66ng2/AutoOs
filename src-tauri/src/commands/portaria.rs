//! Administração da Portaria Digital (PR 4).
use super::auth::{
    empresa_da_sessao, record_security_event, require_active_session_company_id,
    require_permission, require_sensitive_access, require_sensitive_access_without_touch,
    SecurityProfileSummary, PERMISSION_COMMUNICATION_SETTINGS, PERMISSION_DELETE_RECORDS,
};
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

/// Frase para o operador a partir do erro original do banco (antes de sanitizar): os gatilhos da
/// 0074 sobem `RAISE EXCEPTION 'PORTARIA_…'` (SQLSTATE P0001), que o mapeador genérico esconde.
fn frase_portaria(mensagem: &str, constraint: Option<&str>) -> Option<&'static str> {
    if constraint == Some("uq_portaria_config_numero") {
        Some("Este número já está configurado em outra portaria.")
    } else if constraint == Some("chk_portaria_assuntos_whatsapp_telefone") {
        Some("Informe o WhatsApp de encaminhamento com DDI e DDD (10 a 15 dígitos, ex.: 5571984214556).")
    } else if constraint == Some("chk_portaria_assuntos_whatsapp_nome") {
        Some("O nome do contato WhatsApp deve ter até 80 caracteres.")
    } else if mensagem.contains("PORTARIA_HORARIO_INVALIDO") {
        Some("O horário informado é inválido.")
    } else if mensagem.contains("PORTARIA_FUSO_INVALIDO") {
        Some("O fuso horário informado é inválido.")
    } else {
        None
    }
}

/// Classifica pelo erro original e só depois sanitiza: o código técnico (`AUTOOS:…#ref`) continua,
/// a frase vira a explicação do campo a corrigir.
fn erro_portaria(e: sqlx::Error) -> String {
    let frase = e
        .as_database_error()
        .and_then(|banco| frase_portaria(banco.message(), banco.constraint()));
    let resposta = super::operator_errors::mapear_erro_sql(e);
    match frase {
        Some(frase) => super::operator_errors::trocar_frase(&resposta, frase),
        None => resposta,
    }
}

const CONFLITO_ASSUNTO: &str = "Conflito de concorrência: o assunto foi alterado em outro computador (ou já existe com este código). Recarregue a lista antes de salvar novamente.";
const COLUNAS_ASSUNTO: &str =
    "id,empresa_id,codigo,rotulo,descricao,responsaveis,whatsapp_encaminhamento_nome,whatsapp_encaminhamento_telefone,ordem,ativo,atualizado_em::text";
const CONFLITO_CONFIG: &str = "Conflito de concorrência: a configuração da portaria foi alterada em outro computador. Recarregue a configuração antes de salvar novamente.";

fn token_de_concorrencia(token: Option<&str>) -> Option<&str> {
    token.map(str::trim).filter(|t| !t.is_empty())
}

fn conferir_perfil(perfil: &SecurityProfileSummary, informado: i32) -> Result<(), String> {
    if perfil.id != informado {
        Err("O perfil informado não corresponde à sessão.".into())
    } else {
        Ok(())
    }
}

/// Auditoria das mutações: quem, o quê e o identificador; nunca o conteúdo do contato.
async fn auditar(evento: &str, perfil: &SecurityProfileSummary, empresa_id: i32, detalhe: String) {
    record_security_event(
        evento,
        Some(perfil),
        format!("empresa_id={empresa_id}; {detalhe}"),
        true,
    )
    .await;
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
    /// Token da configuração carregada (`atualizado_em`); `None` só para a primeira gravação.
    #[serde(default)]
    pub atualizado_em: Option<String>,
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
    pub whatsapp_encaminhamento_nome: Option<String>,
    pub whatsapp_encaminhamento_telefone: Option<String>,
    pub ordem: i32,
    pub ativo: bool,
    pub atualizado_em: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortariaAssuntoInput {
    pub empresa_id: i32,
    pub codigo: String,
    pub rotulo: String,
    pub descricao: Option<String>,
    pub responsaveis: Vec<String>,
    #[serde(default)]
    pub whatsapp_encaminhamento_nome: Option<String>,
    #[serde(default)]
    pub whatsapp_encaminhamento_telefone: Option<String>,
    pub ordem: i32,
    pub ativo: bool,
    /// Token do assunto carregado (`atualizado_em`); `None` só para assunto novo.
    pub esperado_atualizado_em: Option<String>,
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
    pub problema_descricao: Option<String>,
    pub responsaveis: Option<Vec<String>>,
    pub marcacoes: Vec<String>,
    pub reconhecido_autoos: bool,
    pub ultima_entrada_em: String,
    pub encaminhada_em: Option<String>,
    pub pendentes: i64,
}

const SELECT_CONFIG: &str = "SELECT empresa_id,phone_number_id,waba_id,flow_id,ativa,modo_observacao,fuso,horario,ARRAY(SELECT to_char(f,'YYYY-MM-DD') FROM unnest(portaria_config.feriados) f) as feriados,atraso_primeira_resposta_s,sessao_expira_horas,lembrete_apos_min,retencao_meses,criado_em::text,atualizado_em::text FROM portaria_config WHERE empresa_id=$1";

async fn ler_config(p: &sqlx::PgPool, empresa_id: i32) -> Result<Option<PortariaConfig>, String> {
    sqlx::query_as(SELECT_CONFIG)
        .bind(empresa_id)
        .fetch_optional(p)
        .await
        .map_err(erro_portaria)
}

#[tauri::command]
pub async fn portaria_obter_config(empresa_id: i32) -> Result<Option<PortariaConfig>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    ler_config(&p, a).await
}

/// Primeira gravação: INSERT que não sobrescreve uma configuração criada no meio tempo.
const INSERIR_CONFIG: &str = "INSERT INTO portaria_config(empresa_id,phone_number_id,waba_id,flow_id,ativa,modo_observacao,fuso,horario,feriados,atraso_primeira_resposta_s,sessao_expira_horas,lembrete_apos_min,retencao_meses) VALUES($1,$2,$3,$4,$5,$6,$7,$8,ARRAY(SELECT d::date FROM unnest($9::text[]) d),$10,$11,$12,$13) ON CONFLICT(empresa_id) DO NOTHING";
/// Edição: só grava se a linha ainda é a que a tela carregou (`atualizado_em = $14`).
const ATUALIZAR_CONFIG: &str = "UPDATE portaria_config SET phone_number_id=$2,waba_id=$3,flow_id=$4,ativa=$5,modo_observacao=$6,fuso=$7,horario=$8,feriados=ARRAY(SELECT d::date FROM unnest($9::text[]) d),atraso_primeira_resposta_s=$10,sessao_expira_horas=$11,lembrete_apos_min=$12,retencao_meses=$13,atualizado_em=now() WHERE empresa_id=$1 AND atualizado_em=$14::timestamptz";

#[tauri::command]
pub async fn portaria_salvar_config(input: PortariaConfigInput) -> Result<PortariaConfig, String> {
    let perfil = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(input.empresa_id, a)?;
    let token = token_de_concorrencia(input.atualizado_em.as_deref());
    let consulta = sqlx::query(if token.is_some() {
        ATUALIZAR_CONFIG
    } else {
        INSERIR_CONFIG
    })
    .bind(a)
    .bind(&input.phone_number_id)
    .bind(&input.waba_id)
    .bind(&input.flow_id)
    .bind(input.ativa)
    .bind(input.modo_observacao)
    .bind(&input.fuso)
    .bind(&input.horario)
    .bind(&input.feriados)
    .bind(input.atraso_primeira_resposta_s)
    .bind(input.sessao_expira_horas)
    .bind(input.lembrete_apos_min)
    .bind(input.retencao_meses);
    let consulta = match token {
        Some(token) => consulta.bind(token),
        None => consulta,
    };
    let gravadas = consulta
        .execute(&p)
        .await
        .map_err(erro_portaria)?
        .rows_affected();
    if gravadas == 0 {
        return Err(CONFLITO_CONFIG.into());
    }
    auditar(
        "PORTARIA_CONFIG_UPDATED",
        &perfil,
        a,
        format!(
            "ativa={}; modo_observacao={}; criada={}",
            input.ativa,
            input.modo_observacao,
            token.is_none()
        ),
    )
    .await;
    ler_config(&p, a)
        .await?
        .ok_or("Não foi possível carregar a configuração salva.".into())
}

/// Lista de atendimentos. Cliente do AutoOS reconhecido pelo telefone pode não ter linha em
/// `portaria_contatos` (pula o formulário): a identidade vem do cadastro em `clientes` (mesma
/// empresa) e do nome de tratamento da sessão. A busca usa os mesmos campos, e o CNPJ/CPF também
/// casa só pelos dígitos (com ou sem máscara dos dois lados).
const LISTAR_SESSOES: &str = "WITH base AS (
  SELECT s.*, c.cnpj AS c_cnpj, c.razao_social AS c_razao, c.nome_contato AS c_nome, c.whatsapp_contato AS c_whats, c.situacao_cnpj AS c_situacao,
         NULLIF(btrim(cl.razao_social),'') AS cl_razao, NULLIF(btrim(cl.nome_fantasia),'') AS cl_fantasia, NULLIF(btrim(cl.nome),'') AS cl_nome,
         NULLIF(regexp_replace(COALESCE(cl.documento, cl.cpf_cnpj, ''),'[^0-9]','','g'),'') AS cl_doc
  FROM portaria_sessoes s
  LEFT JOIN portaria_contatos c ON c.id=s.contato_id AND c.empresa_id=s.empresa_id
  LEFT JOIN clientes cl ON cl.id=s.cliente_id AND cl.empresa_id=s.empresa_id
  WHERE s.empresa_id=$1 AND ($2::text IS NULL OR s.estado=$2)
)
SELECT b.id,b.empresa_id,b.protocolo,b.estado,b.telefone_wa,b.nome_perfil,
  COALESCE(b.c_cnpj, CASE WHEN length(b.cl_doc) IN (11, 14) THEN b.cl_doc END) AS cnpj,
  COALESCE(b.c_razao, b.cl_razao, b.cl_fantasia, b.cl_nome) AS razao_social,
  COALESCE(b.c_nome, NULLIF(btrim(b.nome_tratamento),'')) AS nome_contato,
  b.c_whats AS whatsapp_contato, b.c_situacao AS situacao_cnpj,
  b.assunto_codigo,b.problema_descricao,b.responsaveis,b.marcacoes,b.reconhecido_autoos,b.ultima_entrada_em::text,b.encaminhada_em::text,
  (SELECT count(*) FROM portaria_acoes ac WHERE ac.sessao_id=b.id AND ac.estado IN ('PENDENTE','ENVIANDO')) AS pendentes
FROM base b
WHERE $3::text IS NULL
   OR concat_ws(' ',b.protocolo,b.telefone_wa,b.nome_perfil,b.c_cnpj,b.c_razao,b.c_nome,b.nome_tratamento,b.cl_razao,b.cl_fantasia,b.cl_nome,b.cl_doc) ILIKE '%'||$3||'%'
   OR (length(regexp_replace($3,'[^0-9]','','g'))>=3
       AND concat_ws(' ',b.c_cnpj,b.cl_doc) LIKE '%'||regexp_replace($3,'[^0-9]','','g')||'%')
ORDER BY b.ultima_entrada_em DESC, b.id DESC LIMIT $4 OFFSET $5";

/// `segundo_plano` = recarga ao vivo/foco: exige sessão desbloqueada, mas não a renova.
fn sessao_para_leitura(segundo_plano: Option<bool>) -> Result<SecurityProfileSummary, String> {
    if segundo_plano == Some(true) {
        require_sensitive_access_without_touch()
    } else {
        require_sensitive_access()
    }
}

#[tauri::command]
pub async fn portaria_listar_sessoes(
    empresa_id: i32,
    estado_filtro: Option<String>,
    busca: Option<String>,
    limite: Option<i64>,
    offset: Option<i64>,
    segundo_plano: Option<bool>,
) -> Result<Vec<PortariaSessaoResumo>, String> {
    let _ = sessao_para_leitura(segundo_plano)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = empresa_da_sessao(&p, segundo_plano).await?;
    conferir_empresa(empresa_id, a)?;
    let n = limite.unwrap_or(100).clamp(1, 200);
    let deslocamento = offset.unwrap_or(0).max(0);
    sqlx::query_as(LISTAR_SESSOES)
        .bind(a)
        .bind(estado_filtro)
        .bind(
            busca
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
        )
        .bind(n)
        .bind(deslocamento)
        .fetch_all(&p)
        .await
        .map_err(erro_portaria)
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
    conferir_perfil(&perfil, profile_id)?;
    let estado: String = sqlx::query_scalar("SELECT public.portaria_encerrar_sessao($1,$2,$3)")
        .bind(a)
        .bind(sessao_id)
        .bind(profile_id)
        .fetch_one(&p)
        .await
        .map_err(erro_portaria)?;
    auditar(
        "PORTARIA_ATENDIMENTO_ENCERRADO",
        &perfil,
        a,
        format!("sessao_id={sessao_id}"),
    )
    .await;
    Ok(estado)
}
#[tauri::command]
pub async fn portaria_listar_assuntos(empresa_id: i32) -> Result<Vec<PortariaAssunto>, String> {
    let _ = require_sensitive_access()?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUNAS_ASSUNTO} FROM portaria_assuntos WHERE empresa_id=$1 ORDER BY ordem,codigo"
    )))
    .bind(a)
    .fetch_all(&p)
    .await
    .map_err(erro_portaria)
}
#[tauri::command]
pub async fn portaria_salvar_assunto(
    input: PortariaAssuntoInput,
) -> Result<PortariaAssunto, String> {
    let perfil = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(input.empresa_id, a)?;
    let whatsapp_nome = input
        .whatsapp_encaminhamento_nome
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let whatsapp_telefone = input
        .whatsapp_encaminhamento_telefone
        .as_deref()
        .map(|s| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>())
        .filter(|s| !s.is_empty());
    let token = token_de_concorrencia(input.esperado_atualizado_em.as_deref());
    let sql = if token.is_some() {
        format!("UPDATE portaria_assuntos SET rotulo=$3,descricao=$4,responsaveis=$5,whatsapp_encaminhamento_nome=$6,whatsapp_encaminhamento_telefone=$7,ordem=$8,ativo=$9,atualizado_em=now() WHERE empresa_id=$1 AND codigo=$2 AND atualizado_em=$10::timestamptz RETURNING {COLUNAS_ASSUNTO}")
    } else {
        format!("INSERT INTO portaria_assuntos(empresa_id,codigo,rotulo,descricao,responsaveis,whatsapp_encaminhamento_nome,whatsapp_encaminhamento_telefone,ordem,ativo) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(empresa_id,codigo) DO NOTHING RETURNING {COLUNAS_ASSUNTO}")
    };
    let consulta = sqlx::query_as::<_, PortariaAssunto>(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(a)
        .bind(input.codigo)
        .bind(input.rotulo.trim())
        .bind(input.descricao)
        .bind(input.responsaveis)
        .bind(whatsapp_nome)
        .bind(whatsapp_telefone)
        .bind(input.ordem)
        .bind(input.ativo);
    let consulta = match token {
        Some(token) => consulta.bind(token),
        None => consulta,
    };
    let salvo = consulta
        .fetch_optional(&p)
        .await
        .map_err(erro_portaria)?
        .ok_or_else(|| CONFLITO_ASSUNTO.to_string())?;
    auditar(
        "PORTARIA_ASSUNTO_SAVED",
        &perfil,
        a,
        format!(
            "assunto_id={}; codigo={}; ativo={}",
            salvo.id, salvo.codigo, salvo.ativo
        ),
    )
    .await;
    Ok(salvo)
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
    let perfil = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    conferir_perfil(&perfil, profile_id)?;
    let c = validar_cnpj(&cnpj).ok_or("Informe um CNPJ válido.")?;
    let novo: PortariaConcorrente = sqlx::query_as("INSERT INTO portaria_concorrentes(empresa_id,cnpj,nome,observacao,criado_por_profile_id) VALUES($1,$2,$3,$4,$5) RETURNING id,empresa_id,cnpj,nome,observacao,criado_em::text").bind(a).bind(c).bind(nome).bind(observacao).bind(profile_id).fetch_one(&p).await.map_err(erro_portaria)?;
    auditar(
        "PORTARIA_CONCORRENTE_ADDED",
        &perfil,
        a,
        format!("concorrente_id={}", novo.id),
    )
    .await;
    Ok(novo)
}
#[tauri::command]
pub async fn portaria_remover_concorrente(empresa_id: i32, id: i32) -> Result<(), String> {
    let perfil = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    let removidos = sqlx::query("DELETE FROM portaria_concorrentes WHERE id=$1 AND empresa_id=$2")
        .bind(id)
        .bind(a)
        .execute(&p)
        .await
        .map_err(erro_portaria)?
        .rows_affected();
    if removidos == 0 {
        return Err("Este concorrente já foi removido ou não existe.".into());
    }
    auditar(
        "PORTARIA_CONCORRENTE_REMOVED",
        &perfil,
        a,
        format!("concorrente_id={id}"),
    )
    .await;
    Ok(())
}
/// Página de contatos: `tem_mais` é verdadeiro quando existe ao menos um contato depois desta página.
#[derive(Debug, Serialize)]
pub struct PaginaContatos {
    pub itens: Vec<PortariaContato>,
    pub tem_mais: bool,
}

#[tauri::command]
pub async fn portaria_listar_contatos(
    empresa_id: i32,
    busca: Option<String>,
    limite: Option<i64>,
    offset: Option<i64>,
    segundo_plano: Option<bool>,
) -> Result<PaginaContatos, String> {
    let _ = sessao_para_leitura(segundo_plano)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = empresa_da_sessao(&p, segundo_plano).await?;
    conferir_empresa(empresa_id, a)?;
    let n = limite.unwrap_or(100).clamp(1, 300);
    let deslocamento = offset.unwrap_or(0).max(0);
    // Busca uma linha a mais só para saber se há próxima página.
    let mut itens: Vec<PortariaContato> = sqlx::query_as("SELECT id,empresa_id,cnpj,razao_social,nome_fantasia,situacao_cnpj,nome_contato,whatsapp_contato,marcacoes,verificado_em::text,criado_em::text,atualizado_em::text FROM portaria_contatos WHERE empresa_id=$1 AND ($2::text IS NULL OR concat_ws(' ',cnpj,razao_social,nome_fantasia,nome_contato,whatsapp_contato) ILIKE '%'||$2||'%') ORDER BY atualizado_em DESC, id DESC LIMIT $3 OFFSET $4")
        .bind(a)
        .bind(busca.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
        .bind(n + 1)
        .bind(deslocamento)
        .fetch_all(&p)
        .await
        .map_err(erro_portaria)?;
    let tem_mais = itens.len() as i64 > n;
    itens.truncate(n as usize);
    Ok(PaginaContatos { itens, tem_mais })
}

/// Chaves de identidade do formulário copiadas para o payload das ações da fila.
const CHAVES_IDENTIDADE_PAYLOAD: [&str; 6] = [
    "razao_social",
    "situacao",
    "cnpj",
    "nome_contato",
    "whatsapp_contato",
    "nome",
];

/// Exclusão LGPD: definitiva. Numa única transação apaga o contato e as cópias da identidade
/// (nome do formulário na sessão e campos de identidade nos payloads das ações). Audita quem
/// excluiu e o ID, nunca os dados do contato.
#[tauri::command]
pub async fn portaria_excluir_contato(empresa_id: i32, contato_id: i64) -> Result<(), String> {
    let perfil = require_permission(PERMISSION_DELETE_RECORDS)?;
    let p = get_pool().await.map_err(|e| e.to_string())?;
    let a = require_active_session_company_id(&p).await?;
    conferir_empresa(empresa_id, a)?;
    let mut tx = p.begin().await.map_err(erro_portaria)?;
    let chave: Option<(String,)> = sqlx::query_as(
        "SELECT telefone_chave FROM portaria_contatos WHERE id=$1 AND empresa_id=$2",
    )
    .bind(contato_id)
    .bind(a)
    .fetch_optional(&mut *tx)
    .await
    .map_err(erro_portaria)?;
    let Some((chave,)) = chave else {
        return Err("Este contato já foi excluído ou não existe.".into());
    };
    // Ordem global de locks: conversa antes do contato/sessões (evita deadlock com o Flow).
    sqlx::query("SELECT portaria_travar_conversa($1, $2)")
        .bind(a)
        .bind(&chave)
        .execute(&mut *tx)
        .await
        .map_err(erro_portaria)?;
    let chave: Option<(String,)> = sqlx::query_as(
        "SELECT telefone_chave FROM portaria_contatos WHERE id=$1 AND empresa_id=$2 FOR UPDATE",
    )
    .bind(contato_id)
    .bind(a)
    .fetch_optional(&mut *tx)
    .await
    .map_err(erro_portaria)?;
    let Some((chave,)) = chave else {
        return Err("Este contato já foi excluído ou não existe.".into());
    };
    // Sessões ligadas ao contato ou ao mesmo número (inclui as que já perderam o contato_id).
    sqlx::query(
        "UPDATE portaria_sessoes SET nome_tratamento=NULL, problema_descricao=NULL, atualizado_em=statement_timestamp()
         WHERE empresa_id=$1 AND (contato_id=$2 OR telefone_chave=$3)
           AND (nome_tratamento IS NOT NULL OR problema_descricao IS NOT NULL)",
    )
    .bind(a)
    .bind(contato_id)
    .bind(&chave)
    .execute(&mut *tx)
    .await
    .map_err(erro_portaria)?;
    let mut payload_limpo = String::from("ac.payload");
    for k in CHAVES_IDENTIDADE_PAYLOAD {
        payload_limpo.push_str(&format!(" - '{k}'"));
    }
    let sql = format!(
        "UPDATE portaria_acoes ac SET payload={payload_limpo}
         FROM portaria_sessoes s
         WHERE s.id=ac.sessao_id AND s.empresa_id=ac.empresa_id AND s.empresa_id=$1
           AND (s.contato_id=$2 OR s.telefone_chave=$3)"
    );
    sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(a)
        .bind(contato_id)
        .bind(&chave)
        .execute(&mut *tx)
        .await
        .map_err(erro_portaria)?;
    sqlx::query("DELETE FROM portaria_contatos WHERE id=$1 AND empresa_id=$2")
        .bind(contato_id)
        .bind(a)
        .execute(&mut *tx)
        .await
        .map_err(erro_portaria)?;
    tx.commit().await.map_err(erro_portaria)?;
    auditar(
        "PORTARIA_CONTATO_DELETED",
        &perfil,
        a,
        format!("contato_id={contato_id}"),
    )
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frase_reconhece_marcadores_dos_gatilhos() {
        assert_eq!(
            frase_portaria("PORTARIA_FUSO_INVALIDO", None),
            Some("O fuso horário informado é inválido.")
        );
        assert_eq!(
            frase_portaria("PORTARIA_HORARIO_INVALIDO", None),
            Some("O horário informado é inválido.")
        );
        assert_eq!(
            frase_portaria("duplicate key", Some("uq_portaria_config_numero")),
            Some("Este número já está configurado em outra portaria.")
        );
        assert_eq!(
            frase_portaria("check", Some("chk_portaria_assuntos_whatsapp_telefone")),
            Some("Informe o WhatsApp de encaminhamento com DDI e DDD (10 a 15 dígitos, ex.: 5571984214556).")
        );
        assert_eq!(frase_portaria("outro erro", Some("outra_constraint")), None);
    }

    #[test]
    fn trocar_frase_preserva_o_codigo_estruturado() {
        let resposta = "AUTOOS:DB:P0001#ABCD2345\nNão foi possível concluir esta ação.";
        let trocada = super::super::operator_errors::trocar_frase(
            resposta,
            frase_portaria("PORTARIA_FUSO_INVALIDO", None).unwrap(),
        );
        assert_eq!(
            trocada,
            "AUTOOS:DB:P0001#ABCD2345\nO fuso horário informado é inválido."
        );
    }

    #[test]
    fn token_vazio_conta_como_primeira_gravacao() {
        assert_eq!(token_de_concorrencia(None), None);
        assert_eq!(token_de_concorrencia(Some("  ")), None);
        assert_eq!(
            token_de_concorrencia(Some(" 2026-12-22 10:00:00.123456-03 ")),
            Some("2026-12-22 10:00:00.123456-03")
        );
    }

    #[test]
    fn config_input_aceita_token_ausente_ou_presente() {
        let base = serde_json::json!({
            "empresaId": 1, "phoneNumberId": "123", "wabaId": null, "flowId": null,
            "ativa": false, "modoObservacao": true, "fuso": "America/Bahia",
            "horario": {}, "feriados": [], "atrasoPrimeiraRespostaS": 20,
            "sessaoExpiraHoras": 24, "lembreteAposMin": 30, "retencaoMeses": 12
        });
        let sem: PortariaConfigInput = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(sem.atualizado_em, None);
        let mut com = base;
        com["atualizadoEm"] = serde_json::json!("2026-12-22 10:00:00-03");
        let com: PortariaConfigInput = serde_json::from_value(com).unwrap();
        assert_eq!(com.atualizado_em.as_deref(), Some("2026-12-22 10:00:00-03"));
    }

    #[test]
    fn mutacoes_exigem_permissao_e_auditam() {
        // Guarda contra regressão: cada mutação confere a permissão no backend e audita.
        let fonte = include_str!("portaria.rs");
        for (comando, permissao, evento) in [
            (
                "portaria_salvar_config",
                "PERMISSION_COMMUNICATION_SETTINGS",
                "PORTARIA_CONFIG_UPDATED",
            ),
            (
                "portaria_salvar_assunto",
                "PERMISSION_COMMUNICATION_SETTINGS",
                "PORTARIA_ASSUNTO_SAVED",
            ),
            (
                "portaria_adicionar_concorrente",
                "PERMISSION_COMMUNICATION_SETTINGS",
                "PORTARIA_CONCORRENTE_ADDED",
            ),
            (
                "portaria_remover_concorrente",
                "PERMISSION_COMMUNICATION_SETTINGS",
                "PORTARIA_CONCORRENTE_REMOVED",
            ),
            (
                "portaria_excluir_contato",
                "PERMISSION_DELETE_RECORDS",
                "PORTARIA_CONTATO_DELETED",
            ),
        ] {
            let inicio = fonte.find(&format!("pub async fn {comando}(")).unwrap();
            let resto = &fonte[inicio..fonte.find("#[cfg(test)]").unwrap()];
            let fim = resto[1..]
                .find("#[tauri::command]")
                .map_or(resto.len(), |i| i + 1);
            let corpo = &resto[..fim];
            assert!(
                corpo.contains(&format!("require_permission({permissao})")),
                "{comando} sem {permissao}"
            );
            assert!(corpo.contains(evento), "{comando} sem auditoria {evento}");
        }
    }
}
