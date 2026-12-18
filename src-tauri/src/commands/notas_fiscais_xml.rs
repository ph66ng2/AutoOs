//! Leitura do XML de uma nota fiscal para pré-preencher o cadastro.
//!
//! - NF-e (modelo 55) e NFC-e (modelo 65), layout 4.00 e anteriores: `nfeProc/NFe/infNFe` ou
//!   `NFe/infNFe`. Os dois modelos têm o mesmo leiaute; o tipo sai de `ide/mod` (ou, sem ele,
//!   das posições 21–22 da chave de acesso).
//! - NFS-e do Padrão Nacional (ADN, o que Salvador usa; conferido com uma NFS-e real 1.02 do
//!   Emissor Nacional): `NFSe/infNFSe` com a DPS dentro. Chave de 50 posições no `Id="NFS…"`.
//!
//! Seguro por construção: o leitor não resolve entidades externas e qualquer `<!DOCTYPE>` é
//! recusado (sem DTD não há XXE nem "billion laughs"); só as cinco entidades do XML e
//! referências numéricas são aceitas. O tamanho é limitado antes de ler.
//!
//! Nada aqui bloqueia o cadastro: se o XML não for reconhecido, a tela avisa e o operador
//! preenche à mão.

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::reader::Reader;
use serde::Serialize;

/// Mesmo limite do bucket `notas-fiscais` (migration 0076).
pub const MAX_BYTES_ARQUIVO: usize = 10 * 1024 * 1024;
/// Profundidade máxima de elementos aceita (uma NF-e real fica abaixo de 10).
const PROFUNDIDADE_MAXIMA: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DadosXmlNota {
    /// "NFE", "NFCE" ou "NFSE".
    pub tipo_documento: String,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    /// Valor com ponto decimal, como no XML ("1234.56"); nunca `float` no caminho.
    pub valor_total: Option<String>,
    /// AAAA-MM-DD.
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    /// CNPJ (14) ou CPF (11), só dígitos.
    pub emitente_documento: Option<String>,
    /// Campos encontrados no XML mas descartados por formato inválido (ex.: chave com DV errado).
    pub avisos: Vec<String>,
}

/// Valor de um caractere no cálculo dos DVs do CNPJ alfanumérico e da chave de acesso
/// (NT 2025.001 e IN RFB 2.229/2024): código ASCII − 48. Para dígitos dá o próprio dígito,
/// então a conta das chaves e CNPJs só numéricos não muda; "A" vale 17 e "Z" vale 42.
fn valor_ascii(c: u8) -> u32 {
    u32::from(c - b'0')
}

fn so_digitos_em(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

fn alfanumerico_em(b: &[u8]) -> bool {
    b.iter().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

/// DV módulo 11 com pesos 2 a 9 da direita para a esquerda (resto 0 ou 1 → 0).
fn dv_modulo_11(base: &[u8]) -> u32 {
    let soma: u32 = base
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &c)| valor_ascii(c) * (2 + (i as u32 % 8)))
        .sum();
    let resto = soma % 11;
    if resto < 2 {
        0
    } else {
        11 - resto
    }
}

/// Chave de acesso de NF-e e NFC-e: 44 posições e dígito verificador módulo 11 (pesos 2 a 9 da
/// direita). Desde a NT 2025.001, o CNPJ do emitente (posições 7 a 20) pode ter letras: as 12
/// primeiras posições dele aceitam A–Z e o DV usa o valor ASCII − 48 de cada caractere. O
/// restante (UF, ano e mês, DV do CNPJ, modelo, série, número, código) continua só dígitos.
pub fn chave_acesso_valida(chave: &str) -> bool {
    let b = chave.as_bytes();
    if b.len() != 44 || !so_digitos_em(&b[..6]) || !alfanumerico_em(&b[6..18]) || !so_digitos_em(&b[18..]) {
        return false;
    }
    dv_modulo_11(&b[..43]) == valor_ascii(b[43])
}

/// CNPJ, numérico ou alfanumérico (IN RFB 2.229/2024): 12 posições de 0–9 e A–Z e 2 DVs
/// numéricos, módulo 11 com o valor ASCII − 48 de cada caractere. O CNPJ só de dígitos é o caso
/// particular de sempre. Recusa o de um caractere só repetido ("00000000000000").
pub fn cnpj_valido(cnpj: &str) -> bool {
    let b = cnpj.as_bytes();
    if b.len() != 14 || !alfanumerico_em(&b[..12]) || !so_digitos_em(&b[12..]) || b.iter().all(|&c| c == b[0]) {
        return false;
    }
    dv_modulo_11(&b[..12]) == valor_ascii(b[12]) && dv_modulo_11(&b[..13]) == valor_ascii(b[13])
}

/// CPF: 11 dígitos e os dois DVs módulo 11 (pesos 10..2 e 11..2).
pub fn cpf_valido(cpf: &str) -> bool {
    let b = cpf.as_bytes();
    if b.len() != 11 || !so_digitos_em(b) || b.iter().all(|&c| c == b[0]) {
        return false;
    }
    let dv = |n: usize| {
        let soma: u32 = b[..n]
            .iter()
            .enumerate()
            .map(|(i, &c)| valor_ascii(c) * (n as u32 + 1 - i as u32))
            .sum();
        let resto = soma % 11;
        if resto < 2 {
            0
        } else {
            11 - resto
        }
    };
    dv(9) == valor_ascii(b[9]) && dv(10) == valor_ascii(b[10])
}

/// CNPJ ou CPF como é guardado: sem pontuação, letras em maiúsculas ("12.ABC.345/01DE-35" →
/// "12ABC34501DE35").
pub fn documento_normalizado(valor: &str) -> String {
    valor
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// CPF (11 dígitos) ou CNPJ (14 posições, numérico ou alfanumérico), com os DVs conferidos.
pub fn documento_valido(documento: &str) -> bool {
    cpf_valido(documento) || cnpj_valido(documento)
}

/// Chave de acesso da NFS-e do Padrão Nacional: 50 posições, conferidas por estrutura (o
/// leiaute nacional não usa o módulo 11 da NF-e, e não reproduzimos um DV sem a regra oficial):
///
/// município (7 dígitos) · ambiente gerador (1) · tipo de inscrição (1) · CNPJ/CPF (14, letras
/// aceitas por causa do CNPJ alfanumérico) · número da NFS-e (13 dígitos) · ano e mês (4 dígitos)
/// · código e DV (10, letras e números: a NFS-e real tem "70000IXON8").
pub fn chave_nfse_valida(chave: &str) -> bool {
    let b = chave.as_bytes();
    let digitos = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let alfanum = |r: std::ops::Range<usize>| {
        b[r].iter().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
    };
    b.len() == 50
        && digitos(0..9)
        && alfanum(9..23)
        && digitos(23..40)
        && alfanum(40..50)
}

/// Número da NFS-e gravado na chave (posições 24–36), sem zeros à esquerda.
pub fn numero_da_chave_nfse(chave: &str) -> Option<String> {
    let numero = chave.get(23..36)?.trim_start_matches('0');
    Some(if numero.is_empty() { "0".into() } else { numero.into() })
}

/// Valor monetário do XML ("1234.5", "1234.56") → texto normalizado com duas casas.
pub fn valor_normalizado(valor: &str) -> Option<String> {
    let valor = valor.trim();
    let (inteiro, centavos) = match valor.split_once('.') {
        Some((i, c)) => (i, c),
        None => (valor, ""),
    };
    let ok = (1..=12).contains(&inteiro.len())
        && inteiro.bytes().all(|b| b.is_ascii_digit())
        && centavos.len() <= 2
        && centavos.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| format!("{inteiro}.{centavos:0<2}"))
}

/// "2024-05-10T14:30:00-03:00" ou "2024-05-10" → "2024-05-10".
pub(crate) fn data_normalizada(valor: &str) -> Option<String> {
    let data = valor.trim().get(..10)?;
    chrono::NaiveDate::parse_from_str(data, "%Y-%m-%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

fn so_digitos(valor: &str) -> String {
    valor.chars().filter(char::is_ascii_digit).collect()
}

pub(crate) fn texto_curto(valor: &str, maximo: usize) -> Option<String> {
    let limpo = valor.split_whitespace().collect::<Vec<_>>().join(" ");
    (!limpo.is_empty()).then(|| limpo.chars().take(maximo).collect())
}

fn entidade(referencia: &BytesRef<'_>) -> Result<String, String> {
    if let Ok(Some(c)) = referencia.resolve_char_ref() {
        return Ok(c.to_string());
    }
    let nome = referencia
        .decode()
        .map_err(|_| "XML com codificação inválida.".to_string())?;
    match nome.as_ref() {
        "amp" => Ok("&".into()),
        "lt" => Ok("<".into()),
        "gt" => Ok(">".into()),
        "quot" => Ok("\"".into()),
        "apos" => Ok("'".into()),
        _ => Err("XML com entidade não suportada.".into()),
    }
}

fn atributo(elemento: &BytesStart<'_>, nome: &[u8]) -> Option<String> {
    elemento
        .attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == nome)
        .map(|a| String::from_utf8_lossy(&a.value).into_owned())
}

/// Campos brutos lidos, por caminho (nomes locais, sem prefixo de namespace).
#[derive(Default)]
struct Coleta {
    raiz_nfe: bool,
    raiz_nfse: bool,
    id_inf_nfe: Option<String>,
    id_inf_nfse: Option<String>,
    campos: Vec<(String, String)>,
}

impl Coleta {
    fn primeiro(&self, sufixos: &[&str]) -> Option<&str> {
        sufixos.iter().find_map(|sufixo| {
            self.campos
                .iter()
                .find(|(caminho, _)| caminho.ends_with(sufixo))
                .map(|(_, valor)| valor.as_str())
        })
    }
}

fn coletar(bytes: &[u8]) -> Result<Coleta, String> {
    if bytes.len() > MAX_BYTES_ARQUIVO {
        return Err("XML maior que 10 MB.".into());
    }
    let mut leitor = Reader::from_reader(bytes);
    let mut buffer = Vec::new();
    let mut pilha: Vec<String> = Vec::new();
    let mut texto = String::new();
    let mut coleta = Coleta::default();
    let mut viu_elemento = false;

    loop {
        let evento = leitor
            .read_event_into(&mut buffer)
            .map_err(|_| "O arquivo não é um XML válido.".to_string())?;
        match evento {
            Event::DocType(_) => {
                return Err("XML com DOCTYPE não é aceito.".into());
            }
            Event::Start(elemento) => {
                viu_elemento = true;
                let nome = String::from_utf8_lossy(elemento.local_name().as_ref()).into_owned();
                if pilha.is_empty() {
                    coleta.raiz_nfe = matches!(nome.as_str(), "nfeProc" | "NFe");
                    coleta.raiz_nfse = matches!(nome.as_str(), "NFSe" | "nfseProc");
                }
                if nome == "infNFe" && coleta.id_inf_nfe.is_none() {
                    coleta.id_inf_nfe = atributo(&elemento, b"Id");
                }
                if nome == "infNFSe" && coleta.id_inf_nfse.is_none() {
                    coleta.id_inf_nfse = atributo(&elemento, b"Id");
                }
                pilha.push(nome);
                if pilha.len() > PROFUNDIDADE_MAXIMA {
                    return Err("XML com aninhamento excessivo.".into());
                }
                texto.clear();
            }
            Event::Empty(_) => {
                viu_elemento = true;
            }
            Event::Text(conteudo) => {
                let parte = conteudo
                    .decode()
                    .map_err(|_| "XML com codificação inválida.".to_string())?;
                texto.push_str(&parte);
            }
            Event::CData(conteudo) => {
                texto.push_str(&String::from_utf8_lossy(&conteudo));
            }
            Event::GeneralRef(referencia) => {
                texto.push_str(&entidade(&referencia)?);
            }
            Event::End(_) => {
                let caminho = format!("/{}", pilha.join("/"));
                let valor = texto.trim();
                if !valor.is_empty() && coleta.campos.len() < 5_000 {
                    coleta.campos.push((caminho, valor.to_string()));
                }
                texto.clear();
                pilha.pop();
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    if !viu_elemento {
        return Err("O arquivo não é um XML válido.".into());
    }
    Ok(coleta)
}

/// Lê o XML e devolve os campos reconhecidos. `Err` = não é XML, é XML perigoso ou não é uma
/// nota reconhecida (a mensagem vai para a tela como aviso; o cadastro segue à mão).
pub fn ler_xml_nota(bytes: &[u8]) -> Result<DadosXmlNota, String> {
    let coleta = coletar(bytes)?;
    if coleta.raiz_nfe {
        Ok(montar_nfe(&coleta))
    } else if coleta.raiz_nfse {
        Ok(montar_nfse(&coleta))
    } else {
        Err("O XML não é de uma NF-e, NFC-e nem de uma NFS-e reconhecida.".into())
    }
}

/// Modelo do documento na chave de acesso (posições 21–22): "55" NF-e, "65" NFC-e.
pub fn modelo_da_chave(chave: &str) -> Option<&str> {
    (chave.len() == 44).then(|| &chave[20..22])
}

pub(crate) fn tipo_do_modelo(modelo: &str) -> Option<&'static str> {
    match modelo {
        "55" => Some("NFE"),
        "65" => Some("NFCE"),
        _ => None,
    }
}

fn montar_nfe(coleta: &Coleta) -> DadosXmlNota {
    let mut dados = DadosXmlNota {
        tipo_documento: "NFE".into(),
        ..Default::default()
    };
    dados.numero = coleta
        .primeiro(&["/infNFe/ide/nNF"])
        .map(so_digitos)
        .filter(|n| (1..=9).contains(&n.len()));
    dados.serie = coleta
        .primeiro(&["/infNFe/ide/serie"])
        .map(so_digitos)
        .filter(|n| (1..=3).contains(&n.len()));
    dados.data_emissao = coleta
        .primeiro(&["/infNFe/ide/dhEmi", "/infNFe/ide/dEmi"])
        .and_then(data_normalizada);
    dados.valor_total = coleta
        .primeiro(&["/infNFe/total/ICMSTot/vNF"])
        .and_then(valor_normalizado);
    dados.emitente_nome = coleta
        .primeiro(&["/infNFe/emit/xNome"])
        .and_then(|n| texto_curto(n, 200));
    dados.emitente_documento = coleta
        .primeiro(&["/infNFe/emit/CNPJ", "/infNFe/emit/CPF"])
        .map(documento_normalizado);
    if let Some(documento) = dados.emitente_documento.take() {
        if documento_valido(&documento) {
            dados.emitente_documento = Some(documento);
        } else {
            dados
                .avisos
                .push("O CNPJ ou CPF do emitente no XML é inválido (dígito verificador não confere).".into());
        }
    }

    let do_id = coleta
        .id_inf_nfe
        .as_deref()
        .and_then(|id| id.strip_prefix("NFe"))
        .map(str::to_string);
    let do_protocolo = coleta
        .primeiro(&["/protNFe/infProt/chNFe"])
        .map(str::to_string);
    let candidatas: Vec<String> = do_id.into_iter().chain(do_protocolo).collect();
    dados.chave_acesso = candidatas.iter().find(|c| chave_acesso_valida(c)).cloned();
    if dados.chave_acesso.is_none() && !candidatas.is_empty() {
        dados
            .avisos
            .push("A chave de acesso do XML é inválida (dígito verificador não confere).".into());
    }

    let modelo_ide = coleta.primeiro(&["/infNFe/ide/mod"]).map(str::trim);
    let modelo_chave = dados.chave_acesso.as_deref().and_then(modelo_da_chave);
    if let (Some(ide), Some(chave)) = (modelo_ide, modelo_chave) {
        if ide != chave {
            dados.avisos.push(format!(
                "O modelo do XML ({ide}) não confere com o da chave de acesso ({chave}). Confira o tipo."
            ));
        }
    }
    if let Some(modelo) = modelo_ide.or(modelo_chave) {
        match tipo_do_modelo(modelo) {
            Some(tipo) => dados.tipo_documento = tipo.into(),
            None => dados
                .avisos
                .push(format!("Modelo {modelo} não reconhecido; o tipo ficou como NF-e.")),
        }
    }
    dados
}

fn montar_nfse(coleta: &Coleta) -> DadosXmlNota {
    let mut dados = DadosXmlNota {
        tipo_documento: "NFSE".into(),
        ..Default::default()
    };
    dados.numero = coleta
        .primeiro(&["/infNFSe/nNFSe"])
        .map(so_digitos)
        .filter(|n| (1..=15).contains(&n.len()))
        .map(|n| n.chars().take(20).collect());
    dados.serie = coleta
        .primeiro(&["/infDPS/serie"])
        .map(|s| s.trim().to_string())
        .filter(|s| (1..=5).contains(&s.chars().count()));
    dados.data_emissao = coleta
        .primeiro(&["/infDPS/dhEmi", "/infNFSe/dhProc"])
        .and_then(data_normalizada);
    dados.valor_total = coleta
        .primeiro(&["/infDPS/valores/vServPrest/vServ", "/infNFSe/valores/vLiq"])
        .and_then(valor_normalizado);
    dados.emitente_nome = coleta
        .primeiro(&["/infNFSe/emit/xNome"])
        .and_then(|n| texto_curto(n, 200));
    dados.emitente_documento = coleta
        .primeiro(&["/infNFSe/emit/CNPJ", "/infNFSe/emit/CPF"])
        .map(documento_normalizado);
    if let Some(documento) = dados.emitente_documento.take() {
        if documento_valido(&documento) {
            dados.emitente_documento = Some(documento);
        } else {
            dados
                .avisos
                .push("O CNPJ ou CPF do emitente no XML é inválido (dígito verificador não confere).".into());
        }
    }
    // Chave de 50 posições do Padrão Nacional, no Id da infNFSe.
    if let Some(id) = coleta.id_inf_nfse.as_deref() {
        let chave = id.strip_prefix("NFS").unwrap_or(id).trim().to_ascii_uppercase();
        if chave_nfse_valida(&chave) {
            if let (Some(numero), Some(da_chave)) = (&dados.numero, numero_da_chave_nfse(&chave)) {
                if *numero != da_chave {
                    dados.avisos.push(format!(
                        "O número da NFS-e ({numero}) não confere com o da chave ({da_chave}). Confira."
                    ));
                }
            }
            dados.chave_acesso = Some(chave);
        } else {
            dados
                .avisos
                .push("A chave da NFS-e no XML não tem o formato do Padrão Nacional (50 posições).".into());
        }
    }
    dados
}
