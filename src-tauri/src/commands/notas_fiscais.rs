//! Notas fiscais anexadas pelo financeiro (migration 0076; ver docs/NOTAS_FISCAIS.md).
//!
//! Quem vê: a mesma regra de quem vê faturamento no app (`VIEW_EXPENSES`: Finanças, faturado do
//! cliente, valor do estoque). Quem anexa e apaga: quem tem `VIEW_EXPENSES` **e**
//! `FINANCIAL_ACTIONS` (os modelos Financeiro e Administrador; o Técnico tem só
//! `FINANCIAL_ACTIONS` e não passa). Nenhuma permissão nova: chave nova quebraria a lista de
//! perfis de versões antigas do app.
//!
//! Empresa sempre pela sessão; arquivos só no armazenamento (`notas_fiscais_storage`), nunca
//! no banco. Se o armazenamento falhar, nada é gravado no banco.
//!
//! Depois de salva (0077), a nota pode ser editada e receber o arquivo que falta (ou trocar o
//! PDF/XML) sem ser apagada. `campos_do_xml` diz quais campos vieram do XML atual: ao trocar ou
//! acrescentar o XML, só esses e os vazios recebem o valor novo; os digitados à mão ficam.

use base64::Engine;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};
use tracing::{info, warn};

use super::auth::{
    empresa_da_sessao, profile_has_permission, record_security_event,
    require_active_session_company_id, require_permission, require_permission_para_leitura,
    SecurityProfileSummary, PERMISSION_FINANCIAL_ACTIONS, PERMISSION_VIEW_EXPENSES,
};
use super::notas_fiscais_storage::{
    armazenamento_do_ambiente, caminho_novo, caminho_valido, hash_hex, pasta_nova,
    ArmazenamentoNotas, MIME_PDF, MIME_XML,
};
use super::notas_fiscais_pdf::{ler_pdf_nota, MSG_PDF_ILEGIVEL};
use super::notas_fiscais_xml::{
    chave_acesso_valida, chave_nfse_valida, documento_normalizado, documento_valido, ler_xml_nota, modelo_da_chave, DadosXmlNota,
    MAX_BYTES_ARQUIVO,
};

pub const POR_PAGINA: i64 = 10;
const MSG_SEM_PERMISSAO: &str =
    "Só os perfis com Consultar despesas e Ações financeiras (Financeiro e Administrador) anexam, editam ou apagam notas fiscais.";

// ─── Permissões ─────────────────────────────────────────────────────────────

pub fn pode_ver_notas(perfil: &SecurityProfileSummary) -> bool {
    profile_has_permission(perfil, PERMISSION_VIEW_EXPENSES)
}

pub fn pode_gerenciar_notas(perfil: &SecurityProfileSummary) -> bool {
    pode_ver_notas(perfil) && profile_has_permission(perfil, PERMISSION_FINANCIAL_ACTIONS)
}

/// Anexar, editar, acrescentar arquivo e apagar. `require_permission` confere sessão e audita a recusa de FINANCIAL_ACTIONS;
/// a recusa por falta de VIEW_EXPENSES (ex.: Técnico) é auditada aqui.
async fn exigir_gerencia() -> Result<SecurityProfileSummary, String> {
    let perfil = require_permission(PERMISSION_FINANCIAL_ACTIONS)?;
    if !pode_gerenciar_notas(&perfil) {
        record_security_event(
            "PERMISSION_DENIED",
            Some(&perfil),
            "permission=FINANCIAL_ACTIONS+VIEW_EXPENSES (notas fiscais)",
            false,
        )
        .await;
        return Err(MSG_SEM_PERMISSAO.into());
    }
    Ok(perfil)
}

// ─── Tipos ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArquivoNota {
    pub id: i32,
    pub tipo: String,
    pub nome_original: String,
    pub tamanho_bytes: i32,
}

#[derive(Debug, Serialize, FromRow)]
pub struct NotaFiscalRow {
    pub id: i32,
    pub equipamento_id: Option<i32>,
    pub equipamento_resumo: Option<String>,
    pub cliente_id: Option<i32>,
    pub cliente_nome: Option<String>,
    pub tipo_documento: String,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
    pub criado_por_nome: Option<String>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
    /// Campos cujo valor veio do XML atual (os outros foram digitados ou editados à mão).
    pub campos_do_xml: Vec<String>,
    pub arquivos: Json<Vec<ArquivoNota>>,
}

#[derive(Debug, Serialize)]
pub struct PaginaNotasFiscais {
    pub itens: Vec<NotaFiscalRow>,
    pub total: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FiltroNotasFiscais {
    pub busca: Option<String>,
    /// AAAA-MM-DD, inclusivo (data de emissão; sem ela, a data do anexo).
    pub de: Option<String>,
    pub ate: Option<String>,
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub pagina: Option<i64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct ArquivoNotaInput {
    pub nome: String,
    pub conteudo_base64: String,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct NovaNotaFiscalInput {
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub tipo_documento: Option<String>,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
    pub arquivos: Vec<ArquivoNotaInput>,
}

/// Edição dos dados de uma nota já salva. `versao` é o `atualizado_em` que a tela mostrou: se a
/// nota mudou em outro computador depois disso, a edição é recusada em vez de sobrescrever.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct EdicaoNotaFiscalInput {
    pub id: i32,
    pub versao: Option<String>,
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub tipo_documento: Option<String>,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
}

impl EdicaoNotaFiscalInput {
    fn como_nova(&self) -> NovaNotaFiscalInput {
        NovaNotaFiscalInput {
            equipamento_id: self.equipamento_id,
            cliente_id: self.cliente_id,
            tipo_documento: self.tipo_documento.clone(),
            numero: self.numero.clone(),
            serie: self.serie.clone(),
            chave_acesso: self.chave_acesso.clone(),
            valor_total: self.valor_total,
            data_emissao: self.data_emissao.clone(),
            emitente_nome: self.emitente_nome.clone(),
            emitente_documento: self.emitente_documento.clone(),
            observacao: self.observacao.clone(),
            arquivos: Vec::new(),
        }
    }
}

/// Acrescentar o arquivo que falta a uma nota (PDF ou XML) ou, com `substituir`, trocar o que ela
/// já tem do mesmo tipo. `versao` é o `atualizado_em` que a tela mostrou: se outro computador
/// mexeu na nota depois (trocou o mesmo arquivo, por exemplo), o pedido é recusado em vez de
/// apagar um arquivo que este operador nem viu.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct ArquivoDaNotaInput {
    pub nota_id: i32,
    pub versao: Option<String>,
    pub arquivo: ArquivoNotaInput,
    pub substituir: bool,
}

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct ResultadoArquivoNota {
    /// Campos da nota que o XML novo atualizou.
    pub campos_atualizados: Vec<String>,
    /// Avisos para a tela (XML não lido, campo editado à mão mantido etc.).
    pub avisos: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ConteudoArquivoNota {
    pub nome: String,
    pub mime_type: String,
    pub conteudo_base64: String,
}

// ─── Validação (pura) ───────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ArquivoValidado {
    pub tipo: &'static str,
    pub mime: &'static str,
    pub nome_original: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotaValidada {
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub tipo_documento: String,
    pub numero: String,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
    /// Campos iguais aos do XML anexado junto (vazio sem XML).
    pub campos_do_xml: Vec<String>,
}

fn opcional(valor: Option<String>) -> Option<String> {
    valor
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn nome_seguro(nome: &str) -> String {
    let folha = nome.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let limpo: String = folha
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if limpo.is_empty() {
        "nota".into()
    } else {
        limpo
    }
}

fn parece_xml(bytes: &[u8]) -> bool {
    let sem_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    sem_bom
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| *b == b'<')
}

/// Um arquivo recebido da tela → tipo pelo conteúdo (a extensão só precisa concordar).
pub fn validar_arquivo(entrada: &ArquivoNotaInput) -> Result<ArquivoValidado, String> {
    let nome = nome_seguro(&entrada.nome);
    let limpo: String = entrada.conteudo_base64.split_whitespace().collect();
    if limpo.len() > MAX_BYTES_ARQUIVO / 3 * 4 + 8 {
        return Err(format!("{nome}: arquivo maior que 10 MB."));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(limpo)
        .map_err(|_| format!("{nome}: conteúdo inválido."))?;
    if bytes.is_empty() {
        return Err(format!("{nome}: arquivo vazio."));
    }
    if bytes.len() > MAX_BYTES_ARQUIVO {
        return Err(format!("{nome}: arquivo maior que 10 MB."));
    }
    let extensao = nome
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let (tipo, mime) = if bytes.starts_with(b"%PDF-") {
        ("PDF", MIME_PDF)
    } else if parece_xml(&bytes) {
        ("XML", MIME_XML)
    } else {
        return Err(format!("{nome}: envie um PDF ou um XML."));
    };
    let esperado = if tipo == "PDF" { "pdf" } else { "xml" };
    if extensao != esperado {
        return Err(format!(
            "{nome}: o conteúdo é {tipo}, mas a extensão não é .{esperado}."
        ));
    }
    Ok(ArquivoValidado {
        tipo,
        mime,
        nome_original: nome,
        bytes,
    })
}

pub fn validar_arquivos(entradas: &[ArquivoNotaInput]) -> Result<Vec<ArquivoValidado>, String> {
    if entradas.is_empty() {
        return Err("Anexe o PDF ou o XML da nota.".into());
    }
    if entradas.len() > 2 {
        return Err("Uma nota tem no máximo dois arquivos: o PDF e o XML.".into());
    }
    let arquivos = entradas
        .iter()
        .map(validar_arquivo)
        .collect::<Result<Vec<_>, _>>()?;
    if arquivos.len() == 2 && arquivos[0].tipo == arquivos[1].tipo {
        return Err("Uma nota tem no máximo um PDF e um XML.".into());
    }
    Ok(arquivos)
}

pub fn validar_nota(entrada: &NovaNotaFiscalInput) -> Result<NotaValidada, String> {
    let tipo_documento = opcional(entrada.tipo_documento.clone())
        .map(|t| t.to_ascii_uppercase())
        .unwrap_or_else(|| "OUTRO".into());
    if !matches!(tipo_documento.as_str(), "NFE" | "NFCE" | "NFSE" | "OUTRO") {
        return Err("Tipo de documento inválido.".into());
    }
    let numero = opcional(entrada.numero.clone()).ok_or("Informe o número da nota.")?;
    if numero.chars().count() > 20 {
        return Err("Número da nota com mais de 20 caracteres.".into());
    }
    let serie = opcional(entrada.serie.clone());
    if serie.as_ref().is_some_and(|s| s.chars().count() > 5) {
        return Err("Série com mais de 5 caracteres.".into());
    }
    // NFS-e do Padrão Nacional: 50 posições com letras; as outras: 44 posições com DV (com
    // letras no CNPJ do emitente, se ele for alfanumérico). Guardada sem espaços, em maiúsculas.
    let chave_acesso = opcional(entrada.chave_acesso.clone()).map(|c| documento_normalizado(&c));
    if let Some(chave) = chave_acesso.as_ref().filter(|_| tipo_documento == "NFSE") {
        if !chave_nfse_valida(chave) && !chave_acesso_valida(chave) {
            return Err(
                "Chave da NFS-e inválida: são 50 posições (Padrão Nacional), como no PDF da nota."
                    .into(),
            );
        }
    } else if let Some(chave) = &chave_acesso {
        if !chave_acesso_valida(chave) {
            return Err(
                "Chave de acesso inválida: são 44 posições e o dígito verificador não confere."
                    .into(),
            );
        }
        match (tipo_documento.as_str(), modelo_da_chave(chave)) {
            ("NFE", Some("65")) => {
                return Err("A chave de acesso é de uma NFC-e (modelo 65): troque o tipo para NFC-e.".into())
            }
            ("NFCE", Some("55")) => {
                return Err("A chave de acesso é de uma NF-e (modelo 55): troque o tipo para NF-e.".into())
            }
            _ => {}
        }
    }
    let valor_total = match entrada.valor_total {
        Some(v) if !v.is_finite() || !(0.0..1e12).contains(&v) => {
            return Err("Valor total inválido.".into())
        }
        Some(v) => Some((v * 100.0).round() / 100.0),
        None => None,
    };
    let data_emissao = opcional(entrada.data_emissao.clone());
    if let Some(data) = &data_emissao {
        NaiveDate::parse_from_str(data, "%Y-%m-%d")
            .map_err(|_| "Data de emissão inválida.".to_string())?;
    }
    let emitente_nome = opcional(entrada.emitente_nome.clone());
    if emitente_nome.as_ref().is_some_and(|n| n.chars().count() > 200) {
        return Err("Nome do emitente com mais de 200 caracteres.".into());
    }
    // CPF ou CNPJ (numérico ou alfanumérico), com os dígitos verificadores conferidos.
    let emitente_documento = opcional(entrada.emitente_documento.clone())
        .map(|d| documento_normalizado(&d))
        .filter(|d| !d.is_empty());
    if emitente_documento.as_deref().is_some_and(|d| !documento_valido(d)) {
        return Err(
            "CNPJ ou CPF do emitente inválido: confira os dígitos verificadores (o CNPJ pode ter letras)."
                .into(),
        );
    }
    let observacao = opcional(entrada.observacao.clone());
    if observacao.as_ref().is_some_and(|o| o.chars().count() > 500) {
        return Err("Observação com mais de 500 caracteres.".into());
    }
    Ok(NotaValidada {
        equipamento_id: entrada.equipamento_id,
        cliente_id: entrada.cliente_id,
        tipo_documento,
        numero,
        serie,
        chave_acesso,
        valor_total,
        data_emissao,
        emitente_nome,
        emitente_documento,
        observacao,
        campos_do_xml: Vec::new(),
    })
}

// ─── Campos que o XML preenche (puro) ───────────────────────────────────────

/// Campos que o XML preenche, na ordem da tela. O tipo não entra: ele sempre segue o XML
/// reconhecido (o XML diz o que a nota é).
pub const CAMPOS_DO_XML: [&str; 7] = [
    "numero",
    "serie",
    "chave_acesso",
    "valor_total",
    "data_emissao",
    "emitente_nome",
    "emitente_documento",
];

fn rotulo_do_campo(campo: &str) -> &'static str {
    match campo {
        "numero" => "Número",
        "serie" => "Série",
        "chave_acesso" => "Chave de acesso",
        "valor_total" => "Valor total",
        "data_emissao" => "Emissão",
        "emitente_nome" => "Emitente",
        "emitente_documento" => "CNPJ ou CPF do emitente",
        "tipo_documento" => "Tipo",
        "equipamento_id" => "OS",
        "cliente_id" => "Cliente",
        "observacao" => "Observação",
        _ => "Campo",
    }
}

/// Os campos de uma nota que o XML também traz, como texto normalizado (valor "467.40").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CamposNota {
    pub tipo_documento: String,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<String>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
}

impl CamposNota {
    pub fn valor(&self, campo: &str) -> Option<&str> {
        match campo {
            "numero" => self.numero.as_deref(),
            "serie" => self.serie.as_deref(),
            "chave_acesso" => self.chave_acesso.as_deref(),
            "valor_total" => self.valor_total.as_deref(),
            "data_emissao" => self.data_emissao.as_deref(),
            "emitente_nome" => self.emitente_nome.as_deref(),
            "emitente_documento" => self.emitente_documento.as_deref(),
            _ => None,
        }
    }

    fn definir(&mut self, campo: &str, valor: Option<String>) {
        match campo {
            "numero" => self.numero = valor,
            "serie" => self.serie = valor,
            "chave_acesso" => self.chave_acesso = valor,
            "valor_total" => self.valor_total = valor,
            "data_emissao" => self.data_emissao = valor,
            "emitente_nome" => self.emitente_nome = valor,
            "emitente_documento" => self.emitente_documento = valor,
            _ => {}
        }
    }

    pub fn do_xml(dados: &DadosXmlNota) -> Self {
        Self {
            tipo_documento: dados.tipo_documento.clone(),
            numero: dados.numero.clone(),
            serie: dados.serie.clone(),
            chave_acesso: dados.chave_acesso.clone(),
            valor_total: dados.valor_total.clone(),
            data_emissao: dados.data_emissao.clone(),
            emitente_nome: dados.emitente_nome.clone(),
            emitente_documento: dados.emitente_documento.clone(),
        }
    }

    pub fn da_nota(nota: &NotaValidada) -> Self {
        Self {
            tipo_documento: nota.tipo_documento.clone(),
            numero: Some(nota.numero.clone()),
            serie: nota.serie.clone(),
            chave_acesso: nota.chave_acesso.clone(),
            valor_total: nota.valor_total.map(|v| format!("{v:.2}")),
            data_emissao: nota.data_emissao.clone(),
            emitente_nome: nota.emitente_nome.clone(),
            emitente_documento: nota.emitente_documento.clone(),
        }
    }
}

/// Campos salvos com o mesmo valor do XML anexado junto: esses "vieram do XML". O que o
/// operador mudou antes de salvar conta como digitado à mão.
pub fn campos_iguais_ao_xml(nota: &CamposNota, xml: &CamposNota) -> Vec<String> {
    CAMPOS_DO_XML
        .iter()
        .filter(|campo| xml.valor(campo).is_some() && nota.valor(campo) == xml.valor(campo))
        .map(|campo| campo.to_string())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MesclaXml {
    pub campos: CamposNota,
    pub campos_do_xml: Vec<String>,
    pub atualizados: Vec<String>,
    pub avisos: Vec<String>,
}

/// XML novo (acrescentado ou trocado) sobre a nota salva:
/// - campo que veio do XML anterior, ou vazio → recebe o valor do XML novo;
/// - campo digitado ou editado à mão → fica, com aviso se o XML novo diz outra coisa;
/// - campo que o XML novo não traz → fica como está (e deixa de contar como "do XML").
///
/// O tipo sempre segue o XML novo.
pub fn mesclar_xml(atual: &CamposNota, do_xml_atual: &[String], xml: &CamposNota) -> MesclaXml {
    let mut campos = atual.clone();
    let mut campos_do_xml = Vec::new();
    let mut atualizados = Vec::new();
    let mut avisos = Vec::new();
    if campos.tipo_documento != xml.tipo_documento {
        campos.tipo_documento = xml.tipo_documento.clone();
        atualizados.push("tipo_documento".to_string());
    }
    for campo in CAMPOS_DO_XML {
        let Some(novo) = xml.valor(campo) else {
            continue;
        };
        let salvo = atual.valor(campo);
        let veio_do_xml = do_xml_atual.iter().any(|c| c == campo);
        if veio_do_xml || salvo.is_none() || salvo == Some(novo) {
            if salvo != Some(novo) {
                atualizados.push(campo.to_string());
            }
            campos.definir(campo, Some(novo.to_string()));
            campos_do_xml.push(campo.to_string());
        } else {
            avisos.push(format!(
                "{}: mantido o valor digitado à mão ({}); o XML traz {}.",
                rotulo_do_campo(campo),
                salvo.unwrap_or_default(),
                novo
            ));
        }
    }
    MesclaXml {
        campos,
        campos_do_xml,
        atualizados,
        avisos,
    }
}

// ─── Núcleo (genérico no provedor, para os testes) ──────────────────────────

const SELECT_NOTAS: &str = "
    SELECT n.id, n.equipamento_id,
           CASE WHEN e.id IS NULL THEN NULL
                ELSE concat_ws(' ', 'OS #' || e.id, NULLIF(btrim(concat_ws(' ', e.marca, e.modelo)), ''))
           END AS equipamento_resumo,
           n.cliente_id,
           COALESCE(NULLIF(btrim(c.nome), ''), NULLIF(btrim(c.razao_social), ''), c.nome_fantasia) AS cliente_nome,
           n.tipo_documento, n.numero, n.serie, n.chave_acesso,
           n.valor_total::float8 AS valor_total,
           to_char(n.data_emissao, 'YYYY-MM-DD') AS data_emissao,
           n.emitente_nome, n.emitente_documento, n.observacao, n.criado_por_nome,
           to_char(n.criado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS criado_em,
           to_char(n.atualizado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS atualizado_em,
           n.campos_do_xml,
           COALESCE((
               SELECT json_agg(json_build_object('id', a.id, 'tipo', a.tipo,
                          'nome_original', a.nome_original, 'tamanho_bytes', a.tamanho_bytes)
                      ORDER BY a.tipo)
               FROM notas_fiscais_arquivos a
               WHERE a.nota_fiscal_id = n.id AND a.empresa_id = n.empresa_id
           ), '[]'::json) AS arquivos,
           count(*) OVER () AS total
    FROM notas_fiscais n
    LEFT JOIN equipamentos e ON e.id = n.equipamento_id AND e.empresa_id = n.empresa_id
    LEFT JOIN clientes c ON c.id = n.cliente_id AND c.empresa_id = n.empresa_id
    WHERE n.empresa_id = $1
      AND ($2::int IS NULL OR n.equipamento_id = $2)
      AND ($3::int IS NULL OR n.cliente_id = $3)
      AND ($4::date IS NULL OR COALESCE(n.data_emissao, n.criado_em::date) >= $4)
      AND ($5::date IS NULL OR COALESCE(n.data_emissao, n.criado_em::date) <= $5)
      AND ($6::text IS NULL
           OR n.numero ILIKE $6 OR n.chave_acesso ILIKE $6 OR n.emitente_nome ILIKE $6
           OR n.emitente_documento ILIKE $6 OR n.observacao ILIKE $6
           OR c.nome ILIKE $6 OR c.razao_social ILIKE $6 OR c.nome_fantasia ILIKE $6
           OR ($7::int IS NOT NULL AND n.equipamento_id = $7))
    ORDER BY COALESCE(n.data_emissao, n.criado_em::date) DESC, n.id DESC
    LIMIT $8 OFFSET $9";

#[derive(FromRow)]
struct LinhaComTotal {
    #[sqlx(flatten)]
    nota: NotaFiscalRow,
    total: i64,
}

fn data_do_filtro(valor: &Option<String>) -> Result<Option<NaiveDate>, String> {
    opcional(valor.clone())
        .map(|d| {
            NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| "Período inválido.".to_string())
        })
        .transpose()
}

pub async fn listar_com(
    pool: &PgPool,
    empresa_id: i32,
    filtro: &FiltroNotasFiscais,
) -> Result<PaginaNotasFiscais, String> {
    let busca = opcional(filtro.busca.clone());
    let os = busca.as_deref().and_then(|b| {
        b.trim_start_matches('#')
            .trim_start_matches("OS")
            .trim()
            .parse::<i32>()
            .ok()
    });
    let padrao = busca.map(|b| {
        let escapado = b.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        format!("%{escapado}%")
    });
    let pagina = filtro.pagina.unwrap_or(1).max(1);
    let linhas: Vec<LinhaComTotal> = sqlx::query_as(SELECT_NOTAS)
        .bind(empresa_id)
        .bind(filtro.equipamento_id)
        .bind(filtro.cliente_id)
        .bind(data_do_filtro(&filtro.de)?)
        .bind(data_do_filtro(&filtro.ate)?)
        .bind(padrao)
        .bind(os)
        .bind(POR_PAGINA)
        .bind((pagina - 1) * POR_PAGINA)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Não foi possível listar as notas fiscais: {e}"))?;
    let total = linhas.first().map(|l| l.total).unwrap_or(0);
    Ok(PaginaNotasFiscais {
        itens: linhas.into_iter().map(|l| l.nota).collect(),
        total,
    })
}

/// Confere que OS e cliente são da empresa da sessão. Com OS e sem cliente, usa o cliente da OS.
pub async fn resolver_vinculos(
    pool: &PgPool,
    empresa_id: i32,
    nota: &mut NotaValidada,
) -> Result<(), String> {
    resolver_vinculos_exceto(pool, empresa_id, nota, None).await
}

/// Igual a `resolver_vinculos`, sem acusar a própria nota (`ignorar`) como chave repetida.
pub async fn resolver_vinculos_exceto(
    pool: &PgPool,
    empresa_id: i32,
    nota: &mut NotaValidada,
    ignorar: Option<i32>,
) -> Result<(), String> {
    if let Some(equipamento_id) = nota.equipamento_id {
        let cliente_da_os: Option<Option<i32>> = sqlx::query_scalar(
            "SELECT e.cliente_id FROM equipamentos e
             WHERE e.id = $1 AND e.empresa_id = $2",
        )
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir a OS: {e}"))?;
        let Some(cliente_da_os) = cliente_da_os else {
            return Err("OS não encontrada nesta empresa.".into());
        };
        if nota.cliente_id.is_none() {
            nota.cliente_id = cliente_da_os;
        }
    }
    if let Some(cliente_id) = nota.cliente_id {
        let existe: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM clientes WHERE id = $1 AND empresa_id = $2)",
        )
        .bind(cliente_id)
        .bind(empresa_id)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir o cliente: {e}"))?;
        if !existe {
            return Err("Cliente não encontrado nesta empresa.".into());
        }
    }
    if let Some(chave) = &nota.chave_acesso {
        let ja: Option<String> = sqlx::query_scalar(
            "SELECT numero FROM notas_fiscais
             WHERE empresa_id = $1 AND chave_acesso = $2 AND ($3::int IS NULL OR id <> $3)",
        )
        .bind(empresa_id)
        .bind(chave)
        .bind(ignorar)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir a chave de acesso: {e}"))?;
        if let Some(numero) = ja {
            return Err(format!("Esta nota já está anexada (NF {numero})."));
        }
    }
    Ok(())
}

async fn desfazer_envio<A: ArmazenamentoNotas>(armazenamento: &A, caminhos: &[String]) {
    if caminhos.is_empty() {
        return;
    }
    if let Err(erro) = armazenamento.apagar(caminhos).await {
        warn!(quantidade = caminhos.len(), "NOTA_FISCAL_STORAGE_LIMPEZA_FALHOU: {erro}");
    }
}

fn erro_ao_gravar(erro: sqlx::Error) -> String {
    let texto = erro.to_string();
    if texto.contains("ux_notas_fiscais_chave") {
        "Esta nota já está anexada (mesma chave de acesso).".into()
    } else if texto.contains("fk_notas_fiscais_") {
        "A OS ou o cliente não pertence a esta empresa.".into()
    } else {
        format!("Não foi possível salvar a nota: {texto}")
    }
}

/// Envia os arquivos e só então grava a nota. Falha no envio ou no banco: apaga o que subiu
/// e devolve o erro, sem linha no banco.
pub async fn anexar_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    autor: Option<&SecurityProfileSummary>,
    nota: &NotaValidada,
    arquivos: Vec<ArquivoValidado>,
) -> Result<i32, String> {
    let pasta = pasta_nova();
    let mut enviados: Vec<(ArquivoValidado, String, String, i32)> = Vec::new();
    let mut caminhos: Vec<String> = Vec::new();
    for arquivo in arquivos {
        let caminho = caminho_novo(empresa_id, &pasta, arquivo.mime);
        debug_assert!(caminho_valido(&caminho, empresa_id));
        let sha = hash_hex(&arquivo.bytes);
        let tamanho = i32::try_from(arquivo.bytes.len()).unwrap_or(i32::MAX);
        if let Err(erro) = armazenamento
            .gravar(&caminho, arquivo.mime, arquivo.bytes.clone())
            .await
        {
            warn!(empresa_id, "NOTA_FISCAL_STORAGE_GRAVACAO_FALHOU: {erro}");
            desfazer_envio(armazenamento, &caminhos).await;
            return Err(format!(
                "Não foi possível guardar {}: {erro} Nada foi salvo.",
                arquivo.nome_original
            ));
        }
        caminhos.push(caminho.clone());
        enviados.push((arquivo, caminho, sha, tamanho));
    }

    let resultado: Result<i32, sqlx::Error> = async {
        let mut tx = pool.begin().await?;
        let id: i32 = sqlx::query_scalar(
            "INSERT INTO notas_fiscais (empresa_id, pasta, equipamento_id, cliente_id,
                 tipo_documento, numero, serie, chave_acesso, valor_total, data_emissao,
                 emitente_nome, emitente_documento, observacao, criado_por_profile_id,
                 criado_por_nome, campos_do_xml)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric(14,2), $10::date, $11, $12,
                 $13, $14, $15, $16)
             RETURNING id",
        )
        .bind(empresa_id)
        .bind(&pasta)
        .bind(nota.equipamento_id)
        .bind(nota.cliente_id)
        .bind(&nota.tipo_documento)
        .bind(&nota.numero)
        .bind(&nota.serie)
        .bind(&nota.chave_acesso)
        .bind(nota.valor_total)
        .bind(&nota.data_emissao)
        .bind(&nota.emitente_nome)
        .bind(&nota.emitente_documento)
        .bind(&nota.observacao)
        .bind(autor.map(|p| p.id))
        .bind(autor.map(|p| p.nome.clone()))
        .bind(&nota.campos_do_xml)
        .fetch_one(&mut *tx)
        .await?;
        for (arquivo, caminho, sha, tamanho) in &enviados {
            sqlx::query(
                "INSERT INTO notas_fiscais_arquivos (empresa_id, nota_fiscal_id, tipo,
                     storage_path, nome_original, mime_type, tamanho_bytes, sha256)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(empresa_id)
            .bind(id)
            .bind(arquivo.tipo)
            .bind(caminho)
            .bind(&arquivo.nome_original)
            .bind(arquivo.mime)
            .bind(tamanho)
            .bind(sha)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }
    .await;

    match resultado {
        Ok(id) => Ok(id),
        Err(erro) => {
            warn!(empresa_id, %erro, "NOTA_FISCAL_BANCO_FALHOU");
            desfazer_envio(armazenamento, &caminhos).await;
            Err(erro_ao_gravar(erro))
        }
    }
}

#[derive(Debug)]
pub struct NotaExcluida {
    pub numero: Option<String>,
    pub chave_acesso: Option<String>,
    pub caminhos: Vec<String>,
}

/// Apaga a nota do banco e depois os arquivos do armazenamento. Se a limpeza do armazenamento
/// falhar, a nota já saiu (o arquivo sem dono fica só no bucket privado e vai para o log).
pub async fn excluir_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    nota_id: i32,
) -> Result<NotaExcluida, String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let caminhos: Vec<String> = sqlx::query_scalar(
        "SELECT a.storage_path FROM notas_fiscais_arquivos a
         JOIN notas_fiscais n ON n.id = a.nota_fiscal_id AND n.empresa_id = a.empresa_id
         WHERE n.id = $1 AND n.empresa_id = $2
         FOR UPDATE",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let apagada: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "DELETE FROM notas_fiscais WHERE id = $1 AND empresa_id = $2
         RETURNING numero, chave_acesso",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let Some((numero, chave_acesso)) = apagada else {
        return Err("Nota fiscal não encontrada (talvez já tenha sido apagada).".into());
    };
    tx.commit()
        .await
        .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let caminhos: Vec<String> = caminhos
        .into_iter()
        .filter(|c| caminho_valido(c, empresa_id))
        .collect();
    desfazer_envio(armazenamento, &caminhos).await;
    Ok(NotaExcluida {
        numero,
        chave_acesso,
        caminhos,
    })
}

/// Lê um arquivo da nota e confere o SHA-256 gravado no anexo.
pub async fn ler_arquivo_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    arquivo_id: i32,
) -> Result<(String, String, Vec<u8>), String> {
    let linha: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT storage_path, nome_original, mime_type, sha256
         FROM notas_fiscais_arquivos WHERE id = $1 AND empresa_id = $2",
    )
    .bind(arquivo_id)
    .bind(empresa_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Não foi possível abrir o arquivo: {e}"))?;
    let (caminho, nome, mime, sha) =
        linha.ok_or("Arquivo da nota não encontrado nesta empresa.")?;
    if !caminho_valido(&caminho, empresa_id) {
        return Err("Arquivo da nota com caminho inválido.".into());
    }
    let bytes = armazenamento.ler(&caminho).await?;
    if hash_hex(&bytes) != sha {
        warn!(arquivo_id, "NOTA_FISCAL_ARQUIVO_DIVERGENTE");
        return Err("O arquivo no armazenamento não confere com o anexado.".into());
    }
    Ok((nome, mime, bytes))
}

// ─── Editar e acrescentar arquivo ───────────────────────────────────────────

#[derive(FromRow)]
struct NotaSalva {
    tipo_documento: String,
    numero: Option<String>,
    serie: Option<String>,
    chave_acesso: Option<String>,
    valor_total: Option<String>,
    data_emissao: Option<String>,
    emitente_nome: Option<String>,
    emitente_documento: Option<String>,
    equipamento_id: Option<i32>,
    cliente_id: Option<i32>,
    observacao: Option<String>,
    campos_do_xml: Vec<String>,
    versao: String,
}

impl NotaSalva {
    fn campos(&self) -> CamposNota {
        CamposNota {
            tipo_documento: self.tipo_documento.clone(),
            numero: self.numero.clone(),
            serie: self.serie.clone(),
            chave_acesso: self.chave_acesso.clone(),
            valor_total: self.valor_total.clone(),
            data_emissao: self.data_emissao.clone(),
            emitente_nome: self.emitente_nome.clone(),
            emitente_documento: self.emitente_documento.clone(),
        }
    }
}

async fn nota_para_alterar(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    empresa_id: i32,
    nota_id: i32,
) -> Result<Option<NotaSalva>, sqlx::Error> {
    // `versao` usa o mesmo formato de `atualizado_em` da lista (SELECT_NOTAS).
    sqlx::query_as(
        "SELECT tipo_documento, numero, serie, chave_acesso, valor_total::text AS valor_total,
                to_char(data_emissao, 'YYYY-MM-DD') AS data_emissao, emitente_nome,
                emitente_documento, equipamento_id, cliente_id, observacao, campos_do_xml,
                to_char(atualizado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS versao
         FROM notas_fiscais WHERE id = $1 AND empresa_id = $2
         FOR UPDATE",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .fetch_optional(&mut **tx)
    .await
}

async fn gravar_campos(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    empresa_id: i32,
    nota_id: i32,
    campos: &CamposNota,
    campos_do_xml: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE notas_fiscais SET tipo_documento = $3, numero = $4, serie = $5,
             chave_acesso = $6, valor_total = $7::numeric(14,2), data_emissao = $8::date,
             emitente_nome = $9, emitente_documento = $10, campos_do_xml = $11,
             atualizado_em = now()
         WHERE id = $1 AND empresa_id = $2",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .bind(&campos.tipo_documento)
    .bind(&campos.numero)
    .bind(&campos.serie)
    .bind(&campos.chave_acesso)
    .bind(&campos.valor_total)
    .bind(&campos.data_emissao)
    .bind(&campos.emitente_nome)
    .bind(&campos.emitente_documento)
    .bind(campos_do_xml)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

const MSG_NOTA_SUMIU: &str = "Nota fiscal não encontrada (talvez tenha sido apagada).";
const MSG_NOTA_MUDOU: &str =
    "Esta nota foi alterada em outro computador. Feche, confira os dados novos e edite de novo.";

#[derive(Debug, PartialEq)]
pub struct EdicaoFeita {
    pub numero: String,
    /// Nomes dos campos que mudaram (vazio: nada mudou e nada foi gravado).
    pub alterados: Vec<String>,
}

/// Grava a edição. Campo mudado deixa de contar como "do XML" e passa a valer como digitado à
/// mão. `versao` diferente da salva (outro computador editou antes) recusa sem gravar.
pub async fn editar_com(
    pool: &PgPool,
    empresa_id: i32,
    nota_id: i32,
    nota: &NotaValidada,
    versao: Option<&str>,
) -> Result<EdicaoFeita, String> {
    let falha = |e: sqlx::Error| erro_ao_gravar(e);
    let mut tx = pool.begin().await.map_err(falha)?;
    let salva = nota_para_alterar(&mut tx, empresa_id, nota_id)
        .await
        .map_err(falha)?
        .ok_or(MSG_NOTA_SUMIU)?;
    if versao.is_some_and(|v| v != salva.versao) {
        return Err(MSG_NOTA_MUDOU.into());
    }
    let antes = salva.campos();
    let depois = CamposNota::da_nota(nota);
    let mut alterados: Vec<String> = Vec::new();
    if antes.tipo_documento != depois.tipo_documento {
        alterados.push("tipo_documento".into());
    }
    for campo in CAMPOS_DO_XML {
        if antes.valor(campo) != depois.valor(campo) {
            alterados.push(campo.into());
        }
    }
    if salva.equipamento_id != nota.equipamento_id {
        alterados.push("equipamento_id".into());
    }
    if salva.cliente_id != nota.cliente_id {
        alterados.push("cliente_id".into());
    }
    if salva.observacao != nota.observacao {
        alterados.push("observacao".into());
    }
    if alterados.is_empty() {
        return Ok(EdicaoFeita {
            numero: nota.numero.clone(),
            alterados,
        });
    }
    let campos_do_xml: Vec<String> = salva
        .campos_do_xml
        .into_iter()
        .filter(|c| !alterados.contains(c))
        .collect();
    gravar_campos(&mut tx, empresa_id, nota_id, &depois, &campos_do_xml)
        .await
        .map_err(falha)?;
    sqlx::query(
        "UPDATE notas_fiscais SET equipamento_id = $3, cliente_id = $4, observacao = $5
         WHERE id = $1 AND empresa_id = $2",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .bind(nota.equipamento_id)
    .bind(nota.cliente_id)
    .bind(&nota.observacao)
    .execute(&mut *tx)
    .await
    .map_err(falha)?;
    tx.commit().await.map_err(falha)?;
    Ok(EdicaoFeita {
        numero: nota.numero.clone(),
        alterados,
    })
}

/// A nota que vai receber o arquivo: pasta no armazenamento e se já tem um arquivo do tipo.
#[derive(Debug, Clone)]
pub struct AlvoArquivo {
    pub nota_id: i32,
    pub pasta: String,
    pub ja_tem: bool,
    /// Versão da nota que a tela viu; conferida de novo dentro da transação.
    pub versao: Option<String>,
}

const MSG_ARQUIVO_MUDOU: &str = "Esta nota foi alterada em outro computador (talvez o arquivo já \
    tenha sido trocado). Feche, confira a nota e tente de novo. Nada foi salvo.";

/// Confere a nota antes de subir o arquivo: existe, é da empresa e não mudou desde que a tela a
/// mostrou (`versao`). A mesma conferência se repete com a nota travada, na transação.
pub async fn alvo_do_arquivo(
    pool: &PgPool,
    empresa_id: i32,
    nota_id: i32,
    tipo: &str,
    versao: Option<&str>,
) -> Result<AlvoArquivo, String> {
    let linha: Option<(String, bool, String)> = sqlx::query_as(
        "SELECT n.pasta, EXISTS (
                SELECT 1 FROM notas_fiscais_arquivos a
                WHERE a.nota_fiscal_id = n.id AND a.empresa_id = n.empresa_id AND a.tipo = $3),
                to_char(n.atualizado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM notas_fiscais n WHERE n.id = $1 AND n.empresa_id = $2",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .bind(tipo)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Não foi possível conferir a nota: {e}"))?;
    let (pasta, ja_tem, atual) = linha.ok_or(MSG_NOTA_SUMIU)?;
    if versao.is_some_and(|v| v != atual) {
        return Err(MSG_ARQUIVO_MUDOU.into());
    }
    Ok(AlvoArquivo {
        nota_id,
        pasta,
        ja_tem,
        versao: versao.map(str::to_string),
    })
}

/// O resultado da mescla do XML precisa passar pela mesma validação da edição: senão um XML de
/// NFC-e sobre uma chave de NF-e digitada à mão (por exemplo) gravaria uma nota que a própria
/// edição recusa depois.
fn conferir_mescla(salva: &NotaSalva, campos: &CamposNota) -> Result<(), String> {
    let entrada = NovaNotaFiscalInput {
        equipamento_id: salva.equipamento_id,
        cliente_id: salva.cliente_id,
        tipo_documento: Some(campos.tipo_documento.clone()),
        numero: campos.numero.clone(),
        serie: campos.serie.clone(),
        chave_acesso: campos.chave_acesso.clone(),
        valor_total: campos.valor_total.as_deref().and_then(|v| v.parse().ok()),
        data_emissao: campos.data_emissao.clone(),
        emitente_nome: campos.emitente_nome.clone(),
        emitente_documento: campos.emitente_documento.clone(),
        observacao: salva.observacao.clone(),
        arquivos: Vec::new(),
    };
    validar_nota(&entrada).map(|_| ()).map_err(|erro| {
        format!(
            "Com este XML a nota ficaria inconsistente: {erro} Os campos digitados à mão são \
             mantidos ao trocar o XML; corrija-os em \"Editar nota\" (apague a chave, por exemplo, \
             para o XML preenchê-la) e tente de novo. Nada foi salvo."
        )
    })
}

fn erro_ao_gravar_arquivo(erro: sqlx::Error, tipo: &str) -> String {
    let texto = erro.to_string();
    if texto.contains("uq_notas_fiscais_arquivos_tipo") {
        format!("A nota já tem {tipo} (outro computador acabou de anexar). Nada foi salvo.")
    } else if texto.contains("ux_notas_fiscais_chave") {
        "Outra nota desta empresa já tem a chave de acesso deste XML. Nada foi salvo.".into()
    } else {
        format!("Não foi possível salvar o arquivo: {texto} Nada foi salvo.")
    }
}

/// Acrescenta o arquivo que falta ou, com `substituir`, troca o do mesmo tipo, sem apagar a nota.
///
/// Ordem igual à do anexo: o arquivo novo sobe primeiro; numa transação o anexo antigo sai do
/// banco, o novo entra e, se for XML lido, os campos são mesclados (`mesclar_xml`). Falha no
/// envio ou no banco: o que subiu é apagado e nada muda. O arquivo antigo só sai do
/// armazenamento depois do commit; se essa limpeza falhar, vai para o log.
pub async fn acrescentar_arquivo_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    alvo: &AlvoArquivo,
    arquivo: ArquivoValidado,
    substituir: bool,
    xml: Option<&CamposNota>,
) -> Result<ResultadoArquivoNota, String> {
    let tipo = arquivo.tipo;
    if alvo.ja_tem && !substituir {
        return Err(format!("A nota já tem {tipo}. Use \"Trocar {tipo}\" para substituí-lo."));
    }
    let caminho = caminho_novo(empresa_id, &alvo.pasta, arquivo.mime);
    if !caminho_valido(&caminho, empresa_id) {
        return Err("Pasta da nota inválida no armazenamento.".into());
    }
    let sha = hash_hex(&arquivo.bytes);
    let tamanho = i32::try_from(arquivo.bytes.len()).unwrap_or(i32::MAX);
    if let Err(erro) = armazenamento
        .gravar(&caminho, arquivo.mime, arquivo.bytes.clone())
        .await
    {
        warn!(empresa_id, "NOTA_FISCAL_STORAGE_GRAVACAO_FALHOU: {erro}");
        return Err(format!(
            "Não foi possível guardar {}: {erro} Nada foi salvo.",
            arquivo.nome_original
        ));
    }

    let resultado: Result<(Option<String>, ResultadoArquivoNota), String> = async {
        let falha = |e: sqlx::Error| erro_ao_gravar_arquivo(e, tipo);
        let mut tx = pool.begin().await.map_err(falha)?;
        let salva = nota_para_alterar(&mut tx, empresa_id, alvo.nota_id)
            .await
            .map_err(falha)?
            .ok_or(MSG_NOTA_SUMIU)?;
        if alvo.versao.as_deref().is_some_and(|v| v != salva.versao) {
            return Err(MSG_ARQUIVO_MUDOU.to_string());
        }
        let antigo: Option<String> = if substituir {
            sqlx::query_scalar(
                "DELETE FROM notas_fiscais_arquivos
                 WHERE nota_fiscal_id = $1 AND empresa_id = $2 AND tipo = $3
                 RETURNING storage_path",
            )
            .bind(alvo.nota_id)
            .bind(empresa_id)
            .bind(tipo)
            .fetch_optional(&mut *tx)
            .await
            .map_err(falha)?
        } else {
            None
        };
        sqlx::query(
            "INSERT INTO notas_fiscais_arquivos (empresa_id, nota_fiscal_id, tipo,
                 storage_path, nome_original, mime_type, tamanho_bytes, sha256)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(empresa_id)
        .bind(alvo.nota_id)
        .bind(tipo)
        .bind(&caminho)
        .bind(&arquivo.nome_original)
        .bind(arquivo.mime)
        .bind(tamanho)
        .bind(&sha)
        .execute(&mut *tx)
        .await
        .map_err(falha)?;
        let mut saida = ResultadoArquivoNota::default();
        match xml {
            Some(xml) => {
                let mescla = mesclar_xml(&salva.campos(), &salva.campos_do_xml, xml);
                conferir_mescla(&salva, &mescla.campos)?;
                gravar_campos(&mut tx, empresa_id, alvo.nota_id, &mescla.campos, &mescla.campos_do_xml)
                    .await
                    .map_err(falha)?;
                saida.campos_atualizados = mescla.atualizados;
                saida.avisos = mescla.avisos;
            }
            None => {
                // Sem XML lido os campos não mudam; o toque em atualizado_em avisa as outras telas.
                sqlx::query(
                    "UPDATE notas_fiscais SET atualizado_em = now() WHERE id = $1 AND empresa_id = $2",
                )
                .bind(alvo.nota_id)
                .bind(empresa_id)
                .execute(&mut *tx)
                .await
                .map_err(falha)?;
            }
        }
        tx.commit().await.map_err(falha)?;
        Ok((antigo, saida))
    }
    .await;

    match resultado {
        Ok((antigo, saida)) => {
            if let Some(antigo) = antigo.filter(|c| caminho_valido(c, empresa_id)) {
                desfazer_envio(armazenamento, std::slice::from_ref(&antigo)).await;
            }
            Ok(saida)
        }
        Err(erro) => {
            warn!(empresa_id, nota_id = alvo.nota_id, "NOTA_FISCAL_BANCO_FALHOU: {erro}");
            desfazer_envio(armazenamento, std::slice::from_ref(&caminho)).await;
            Err(erro)
        }
    }
}

/// Prazo para ler o texto do PDF. Passou disso (PDF malformado ou enorme), a tela avisa e o
/// cadastro segue à mão; a thread termina sozinha depois.
const PRAZO_LEITURA_PDF: std::time::Duration = std::time::Duration::from_secs(15);

/// Lê o PDF fora da thread do runtime, com prazo. `Err` vira aviso na tela.
async fn ler_pdf_em_segundo_plano(bytes: Vec<u8>) -> Result<DadosXmlNota, String> {
    let leitura = tokio::task::spawn_blocking(move || ler_pdf_nota(&bytes));
    match tokio::time::timeout(PRAZO_LEITURA_PDF, leitura).await {
        Ok(Ok(resultado)) => resultado,
        Ok(Err(_)) => Err(MSG_PDF_ILEGIVEL.into()),
        Err(_) => Err("O PDF demorou demais para ser lido.".into()),
    }
}

/// Lê o XML fora da thread do runtime. `Err` vira aviso na tela.
async fn ler_xml_em_segundo_plano(bytes: Vec<u8>) -> Result<DadosXmlNota, String> {
    tokio::task::spawn_blocking(move || ler_xml_nota(&bytes))
        .await
        .map_err(|_| "Não foi possível ler o XML.".to_string())?
}

// ─── Comandos ───────────────────────────────────────────────────────────────

async fn pool() -> Result<PgPool, String> {
    crate::db::get_pool().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn listar_notas_fiscais(
    filtro: FiltroNotasFiscais,
    segundo_plano: Option<bool>,
) -> Result<PaginaNotasFiscais, String> {
    require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    let pool = pool().await?;
    let empresa_id = empresa_da_sessao(&pool, segundo_plano).await?;
    listar_com(&pool, empresa_id, &filtro).await
}

/// Pré-leitura do XML na tela de anexar. `Err` vira aviso; o cadastro segue à mão.
#[tauri::command]
pub async fn ler_xml_nota_fiscal(conteudo_base64: String) -> Result<DadosXmlNota, String> {
    exigir_gerencia().await?;
    let arquivo = validar_arquivo(&ArquivoNotaInput {
        nome: "nota.xml".into(),
        conteudo_base64,
    })?;
    ler_xml_em_segundo_plano(arquivo.bytes).await
}

/// Pré-leitura do PDF na tela de anexar, para quando não há XML. O que vem da chave é certo;
/// valor, emissão e emitente vêm do texto (a tela pede para conferir). `Err` vira aviso.
#[tauri::command]
pub async fn ler_pdf_nota_fiscal(conteudo_base64: String) -> Result<DadosXmlNota, String> {
    exigir_gerencia().await?;
    let arquivo = validar_arquivo(&ArquivoNotaInput {
        nome: "nota.pdf".into(),
        conteudo_base64,
    })?;
    ler_pdf_em_segundo_plano(arquivo.bytes).await
}

#[tauri::command]
pub async fn anexar_nota_fiscal(input: NovaNotaFiscalInput) -> Result<i32, String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let mut nota = validar_nota(&input)?;
    let arquivos = validar_arquivos(&input.arquivos)?;
    resolver_vinculos(&pool, empresa_id, &mut nota).await?;
    if let Some(xml) = arquivos.iter().find(|a| a.tipo == "XML") {
        if let Ok(dados) = ler_xml_em_segundo_plano(xml.bytes.clone()).await {
            nota.campos_do_xml =
                campos_iguais_ao_xml(&CamposNota::da_nota(&nota), &CamposNota::do_xml(&dados));
        }
    }
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let tipos = arquivos.iter().map(|a| a.tipo).collect::<Vec<_>>().join("+");
    let id = anexar_com(&armazenamento, &pool, empresa_id, Some(&perfil), &nota, arquivos).await?;
    info!(nota_id = id, empresa_id, "NOTA_FISCAL_ANEXADA");
    record_security_event(
        "NOTA_FISCAL_ANEXADA",
        Some(&perfil),
        format!(
            "nota_id={id}; numero={}; equipamento_id={}; cliente_id={}; arquivos={tipos}",
            nota.numero,
            nota.equipamento_id.map(|v| v.to_string()).unwrap_or_default(),
            nota.cliente_id.map(|v| v.to_string()).unwrap_or_default(),
        ),
        true,
    )
    .await;
    Ok(id)
}

#[tauri::command]
pub async fn editar_nota_fiscal(input: EdicaoNotaFiscalInput) -> Result<(), String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let mut nota = validar_nota(&input.como_nova())?;
    resolver_vinculos_exceto(&pool, empresa_id, &mut nota, Some(input.id)).await?;
    let feita = editar_com(&pool, empresa_id, input.id, &nota, input.versao.as_deref()).await?;
    if feita.alterados.is_empty() {
        return Ok(());
    }
    info!(nota_id = input.id, empresa_id, "NOTA_FISCAL_EDITADA");
    record_security_event(
        "NOTA_FISCAL_EDITADA",
        Some(&perfil),
        format!(
            "nota_id={}; numero={}; campos={}",
            input.id,
            feita.numero,
            feita.alterados.join(",")
        ),
        true,
    )
    .await;
    Ok(())
}

/// Acrescenta o PDF ou o XML que falta (ou troca o existente com `substituir`). XML novo é lido
/// e mesclado nos campos (`mesclar_xml`); se não for reconhecido, o arquivo entra e os campos
/// ficam como estão, com aviso.
#[tauri::command]
pub async fn acrescentar_arquivo_nota_fiscal(
    input: ArquivoDaNotaInput,
) -> Result<ResultadoArquivoNota, String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let arquivo = validar_arquivo(&input.arquivo)?;
    let alvo = alvo_do_arquivo(
        &pool,
        empresa_id,
        input.nota_id,
        arquivo.tipo,
        input.versao.as_deref(),
    )
    .await?;
    let mut avisos = Vec::new();
    let xml = if arquivo.tipo == "XML" {
        match ler_xml_em_segundo_plano(arquivo.bytes.clone()).await {
            Ok(dados) => {
                avisos.extend(dados.avisos.iter().cloned());
                Some(CamposNota::do_xml(&dados))
            }
            Err(motivo) => {
                avisos.push(format!("{motivo} Os dados da nota não mudaram."));
                None
            }
        }
    } else {
        None
    };
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let tipo = arquivo.tipo;
    let trocou = alvo.ja_tem && input.substituir;
    let mut resultado = acrescentar_arquivo_com(
        &armazenamento,
        &pool,
        empresa_id,
        &alvo,
        arquivo,
        input.substituir,
        xml.as_ref(),
    )
    .await?;
    avisos.append(&mut resultado.avisos);
    resultado.avisos = avisos;
    let evento = if trocou {
        "NOTA_FISCAL_ARQUIVO_TROCADO"
    } else {
        "NOTA_FISCAL_ARQUIVO_ACRESCENTADO"
    };
    info!(nota_id = input.nota_id, empresa_id, "{evento}");
    record_security_event(
        evento,
        Some(&perfil),
        format!(
            "nota_id={}; arquivo={tipo}; campos={}",
            input.nota_id,
            resultado.campos_atualizados.join(",")
        ),
        true,
    )
    .await;
    Ok(resultado)
}

#[tauri::command]
pub async fn excluir_nota_fiscal(id: i32) -> Result<(), String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id);
    let excluida = match &armazenamento {
        Ok(armazenamento) => excluir_com(armazenamento, &pool, empresa_id, id).await?,
        // Sem provedor nesta conexão a nota ainda sai do banco; o arquivo fica no bucket e o
        // log registra o caminho para limpeza.
        Err(_) => {
            let excluida = excluir_com(&SemArmazenamento, &pool, empresa_id, id).await?;
            warn!(caminhos = ?excluida.caminhos, "NOTA_FISCAL_STORAGE_LIMPEZA_PENDENTE");
            excluida
        }
    };
    record_security_event(
        "NOTA_FISCAL_EXCLUIDA",
        Some(&perfil),
        format!(
            "nota_id={id}; numero={}; chave={}; arquivos={}",
            excluida.numero.unwrap_or_default(),
            excluida.chave_acesso.unwrap_or_default(),
            excluida.caminhos.len()
        ),
        true,
    )
    .await;
    Ok(())
}

/// Conteúdo para a prévia na tela (PDF). Só para quem vê notas.
#[tauri::command]
pub async fn abrir_arquivo_nota_fiscal(arquivo_id: i32) -> Result<ConteudoArquivoNota, String> {
    require_permission(PERMISSION_VIEW_EXPENSES)?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let (nome, mime_type, bytes) = ler_arquivo_com(&armazenamento, &pool, empresa_id, arquivo_id).await?;
    Ok(ConteudoArquivoNota {
        nome,
        mime_type,
        conteudo_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// Salva o arquivo em Documentos/AutoOS/NotasFiscais e mostra no gerenciador de arquivos.
#[tauri::command]
pub async fn baixar_arquivo_nota_fiscal(arquivo_id: i32) -> Result<String, String> {
    require_permission(PERMISSION_VIEW_EXPENSES)?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let (nome, mime, bytes) = ler_arquivo_com(&armazenamento, &pool, empresa_id, arquivo_id).await?;
    let extensao = if mime == MIME_PDF { "pdf" } else { "xml" };
    let base = nome
        .rsplit_once('.')
        .map(|(base, _)| base.to_string())
        .unwrap_or(nome);
    let caminho = tokio::task::spawn_blocking(move || {
        super::util::salvar_arquivo_nota_fiscal(&format!("{base}.{extensao}"), extensao, &bytes)
    })
    .await
    .map_err(|_| "Não foi possível salvar o arquivo.".to_string())??;
    Ok(caminho.to_string_lossy().into_owned())
}

/// Provedor ausente: só para a exclusão seguir quando a conexão não é o Supabase.
struct SemArmazenamento;

impl ArmazenamentoNotas for SemArmazenamento {
    async fn gravar(&self, _: &str, _: &'static str, _: Vec<u8>) -> Result<(), String> {
        Err("Armazenamento de notas indisponível.".into())
    }
    async fn ler(&self, _: &str) -> Result<Vec<u8>, String> {
        Err("Armazenamento de notas indisponível.".into())
    }
    async fn apagar(&self, _: &[String]) -> Result<(), String> {
        Err("Armazenamento de notas indisponível.".into())
    }
}

#[cfg(test)]
#[path = "notas_fiscais_tests.rs"]
mod tests;
