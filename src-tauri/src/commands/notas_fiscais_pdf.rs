//! Leitura do PDF da nota (DANFE da NF-e/NFC-e e DANFSe da NFS-e do Padrão Nacional) para
//! preencher o formulário quando não há XML. O XML continua mandando: o PDF só serve para
//! poupar a digitação, e a tela pede para conferir.
//!
//! O que sai da **chave de acesso** é certo (ela tem dígito verificador): tipo, número, série e
//! CNPJ/CPF do emitente. Valor, emissão e nome do emitente saem do **texto**, pelos rótulos que o
//! leiaute oficial do DANFE e do DANFSe manda imprimir; num PDF fora do padrão podem faltar (a tela
//! avisa e a pessoa preenche).
//!
//! PDF escaneado (só imagem) não tem texto: nada é preenchido. Não há OCR.
//!
//! Desempenho: só a primeira página é lida quando ela basta (ver [`ler_pdf_nota`]).
//!
//! Segurança: o arquivo já chega limitado a 10 MB (`validar_arquivo`). A extração roda numa thread
//! à parte (`spawn_blocking` com prazo, no comando) e dentro de `catch_unwind`: a biblioteca de PDF
//! pode entrar em pânico com um arquivo malformado, e isso vira um aviso em vez de derrubar o app.

use super::notas_fiscais_xml::{
    chave_acesso_valida, chave_nfse_valida, cnpj_valido, cpf_valido, data_normalizada,
    modelo_da_chave, numero_da_chave_nfse, texto_curto, tipo_do_modelo, valor_normalizado,
    DadosXmlNota,
};
use pdf_extract::{Document, PlainTextOutput};

/// Texto além disto é ignorado (o DANFE de uma nota com muitos itens é longo, mas os campos lidos
/// ficam no começo).
const MAX_CARACTERES: usize = 200_000;

pub const MSG_PDF_SEM_TEXTO: &str =
    "O PDF não tem texto para ler (parece uma imagem escaneada).";
pub const MSG_PDF_ILEGIVEL: &str = "Não foi possível ler o texto do PDF.";
pub const MSG_PDF_SEM_CHAVE: &str =
    "Não encontrei a chave de acesso no texto do PDF.";

/// Roda a biblioteca de PDF dentro de `catch_unwind`: pânico ou falha (`None`) viram
/// [`MSG_PDF_ILEGIVEL`].
fn protegido<T>(ler: impl FnOnce() -> Option<T>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(ler))
        .ok()
        .flatten()
        .ok_or_else(|| MSG_PDF_ILEGIVEL.into())
}

/// Texto das páginas dadas, com espaços e quebras de linha reduzidos a um espaço.
fn texto_das_paginas(doc: &Document, paginas: &[u32]) -> Result<String, String> {
    let bruto = protegido(|| {
        let mut texto = String::new();
        {
            let mut saida = PlainTextOutput::new(&mut texto);
            for &pagina in paginas {
                pdf_extract::output_doc_page(doc, &mut saida, pagina).ok()?;
            }
        }
        Some(texto)
    })?;
    let plano = texto_plano(&bruto);
    if plano.is_empty() {
        return Err(MSG_PDF_SEM_TEXTO.into());
    }
    Ok(plano)
}

fn texto_plano(texto: &str) -> String {
    texto
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CARACTERES)
        .collect()
}

/// PDF → campos da nota. `Err` vira aviso na tela; o cadastro segue à mão.
///
/// Lê primeiro só a **primeira página**: o DANFE traz chave, valor total, emissão e canhoto na
/// folha 1, e o DANFSe tem uma folha só. Extrair o texto é o que custa (cerca de 4 ms por folha
/// em release), então um DANFE de 30 folhas cai de ~110 ms para ~11 ms. Se a primeira folha não
/// tiver a chave, lê o PDF inteiro.
pub fn ler_pdf_nota(bytes: &[u8]) -> Result<DadosXmlNota, String> {
    let (doc, paginas) = protegido(|| {
        let mut doc = Document::load_mem(bytes).ok()?;
        if doc.is_encrypted() {
            // DANFE costuma vir "protegido" só com senha de dono: abre com senha vazia.
            doc.decrypt("").ok()?;
        }
        let paginas: Vec<u32> = doc.get_pages().keys().copied().collect();
        Some((doc, paginas))
    })?;
    let Some(&primeira) = paginas.first() else {
        return Err(MSG_PDF_SEM_TEXTO.into());
    };
    let inicio = texto_das_paginas(&doc, &[primeira]).and_then(|texto| ler_texto_da_nota(&texto));
    if inicio.is_ok() || paginas.len() == 1 {
        return inicio;
    }
    ler_texto_da_nota(&texto_das_paginas(&doc, &paginas)?)
}

/// Campos da nota a partir do texto do PDF (separado da extração para os testes).
pub fn ler_texto_da_nota(texto: &str) -> Result<DadosXmlNota, String> {
    let plano = texto_plano(texto);
    if let Some(chave) = chave_nfse_no_texto(&plano) {
        return Ok(montar_nfse(&plano, chave));
    }
    if let Some(chave) = chave_nfe_no_texto(&plano) {
        return Ok(montar_nfe(&plano, chave));
    }
    Err(MSG_PDF_SEM_CHAVE.into())
}

// ─── Chave ──────────────────────────────────────────────────────────────────

fn palavras(plano: &str) -> Vec<&str> {
    plano
        .split(' ')
        .map(|p| p.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|p| !p.is_empty())
        .collect()
}

/// A chave de 50 posições aparece inteira no DANFSe ("CHAVE DE ACESSO DA NFS-e 2927…").
fn chave_nfse_no_texto(plano: &str) -> Option<String> {
    palavras(plano)
        .into_iter()
        .map(str::to_ascii_uppercase)
        .find(|p| chave_nfse_valida(p))
}

/// No DANFE a chave sai em 11 grupos de 4 ("2926 1211 2223 …"); às vezes, inteira.
fn chave_nfe_no_texto(plano: &str) -> Option<String> {
    let palavras: Vec<String> = palavras(plano)
        .into_iter()
        .map(str::to_ascii_uppercase)
        .collect();
    if let Some(inteira) = palavras.iter().find(|p| chave_acesso_valida(p)) {
        return Some(inteira.clone());
    }
    palavras.windows(11).find_map(|grupo| {
        if !grupo.iter().all(|p| p.len() == 4) {
            return None;
        }
        let chave = grupo.concat();
        chave_acesso_valida(&chave).then_some(chave)
    })
}

/// CNPJ (numérico ou alfanumérico) ou CPF guardado na chave; CPF vem com três zeros à frente.
fn documento_da_chave(trecho: &str) -> Option<String> {
    if cnpj_valido(trecho) {
        return Some(trecho.to_string());
    }
    trecho
        .strip_prefix("000")
        .filter(|cpf| cpf_valido(cpf))
        .map(str::to_string)
}

fn sem_zeros_a_esquerda(valor: &str) -> String {
    let limpo = valor.trim_start_matches('0');
    if limpo.is_empty() { "0" } else { limpo }.to_string()
}

// ─── Rótulos do texto ───────────────────────────────────────────────────────

/// O que vem depois do primeiro rótulo encontrado (na ordem da lista).
fn depois_de<'a>(plano: &'a str, rotulos: &[&str]) -> Option<&'a str> {
    rotulos
        .iter()
        .find_map(|rotulo| plano.find(rotulo).map(|i| plano[i + rotulo.len()..].trim_start()))
}

/// Primeira data dd/mm/aaaa entre as próximas palavras → "aaaa-mm-dd".
fn data_logo_apos(trecho: &str) -> Option<String> {
    trecho.split(' ').take(6).find_map(|palavra| {
        let p = palavra.get(..10)?;
        let b = p.as_bytes();
        let formato = b[2] == b'/' && b[5] == b'/'
            && [0, 1, 3, 4, 6, 7, 8, 9].iter().all(|&i| b[i].is_ascii_digit());
        formato
            .then(|| format!("{}-{}-{}", &p[6..10], &p[3..5], &p[..2]))
            .and_then(|d| data_normalizada(&d))
    })
}

/// Primeiro valor em reais entre as próximas palavras ("1.234,56" ou "R$ 1.234,56") → "1234.56".
fn valor_logo_apos(trecho: &str) -> Option<String> {
    trecho
        .split(' ')
        .filter(|p| *p != "R$")
        .take(4)
        .find_map(|palavra| {
            let palavra = palavra.strip_prefix("R$").unwrap_or(palavra);
            let (inteiro, centavos) = palavra.rsplit_once(',')?;
            let grupos_ok = inteiro
                .split('.')
                .enumerate()
                .all(|(i, g)| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit()) && (i == 0 || g.len() == 3));
            (grupos_ok && centavos.len() == 2 && centavos.bytes().all(|c| c.is_ascii_digit()))
                .then(|| format!("{}.{centavos}", inteiro.replace('.', "")))
                .and_then(|v| valor_normalizado(&v))
        })
}

/// Texto entre dois marcadores ("RECEBEMOS DE " … " OS PRODUTOS").
fn entre<'a>(plano: &'a str, inicio: &str, fim: &str) -> Option<&'a str> {
    let depois = &plano[plano.find(inicio)? + inicio.len()..];
    Some(depois[..depois.find(fim)?].trim())
}

fn avisar_faltas(dados: &mut DadosXmlNota) {
    let faltas: Vec<&str> = [
        ("valor total", dados.valor_total.is_none()),
        ("emissão", dados.data_emissao.is_none()),
        ("emitente", dados.emitente_nome.is_none()),
    ]
    .into_iter()
    .filter_map(|(nome, falta)| falta.then_some(nome))
    .collect();
    if !faltas.is_empty() {
        dados.avisos.push(format!(
            "Não encontrei no PDF: {}. Preencha à mão.",
            faltas.join(", ")
        ));
    }
}

// ─── Montagem ───────────────────────────────────────────────────────────────

/// DANFE (NF-e) e DANFE NFC-e: chave em grupos de 4; posições pelo leiaute da chave.
fn montar_nfe(plano: &str, chave: String) -> DadosXmlNota {
    let mut dados = DadosXmlNota {
        tipo_documento: "NFE".into(),
        ..Default::default()
    };
    match modelo_da_chave(&chave).and_then(tipo_do_modelo) {
        Some(tipo) => dados.tipo_documento = tipo.into(),
        None => dados
            .avisos
            .push("Modelo da chave não reconhecido; o tipo ficou como NF-e.".into()),
    }
    dados.serie = Some(sem_zeros_a_esquerda(&chave[22..25]));
    dados.numero = Some(sem_zeros_a_esquerda(&chave[25..34]));
    dados.emitente_documento = documento_da_chave(&chave[6..20]);
    dados.data_emissao = depois_de(
        plano,
        &["DATA DE EMISSÃO", "DATA DA EMISSÃO", "Data de Emissão", "Emissão:", "EMISSÃO:", "Emissão"],
    )
    .and_then(data_logo_apos);
    dados.valor_total = depois_de(
        plano,
        &[
            "VALOR TOTAL DA NOTA",
            "Valor total da nota",
            "VALOR A PAGAR",
            "Valor a Pagar",
            "Valor a pagar",
            "VALOR TOTAL R$",
            "Valor total R$",
        ],
    )
    .and_then(valor_logo_apos);
    // O canhoto do DANFE traz "RECEBEMOS DE <emitente> OS PRODUTOS/SERVIÇOS…".
    dados.emitente_nome = entre(plano, "RECEBEMOS DE ", " OS PRODUTOS").and_then(|n| texto_curto(n, 200));
    dados.chave_acesso = Some(chave);
    avisar_faltas(&mut dados);
    dados
}

/// DANFSe do Padrão Nacional (v2.0): rótulos fixos do leiaute nacional.
fn montar_nfse(plano: &str, chave: String) -> DadosXmlNota {
    let mut dados = DadosXmlNota {
        tipo_documento: "NFSE".into(),
        ..Default::default()
    };
    dados.numero = numero_da_chave_nfse(&chave);
    if let (Some(numero), Some(impresso)) = (
        dados.numero.as_deref(),
        depois_de(plano, &["NÚMERO DA NFS-e"]).and_then(|t| t.split(' ').next()),
    ) {
        if numero != impresso {
            dados.avisos.push(format!(
                "O número impresso ({impresso}) não confere com o da chave ({numero}). Confira."
            ));
        }
    }
    dados.serie = depois_de(plano, &["SÉRIE DA DPS"])
        .and_then(|t| t.split(' ').next())
        .filter(|s| (1..=5).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()))
        .map(str::to_string);
    dados.data_emissao =
        depois_de(plano, &["DATA E HORA DA EMISSÃO DA NFS-e", "DATA E HORA DA EMISSÃO DA DPS"])
            .and_then(data_logo_apos);
    dados.valor_total = depois_de(plano, &["VALOR DA OPERAÇÃO / SERVIÇO", "Valor do Serviço"])
        .and_then(valor_logo_apos);
    // O primeiro "Nome / Nome Empresarial" é o do prestador (o tomador vem depois).
    dados.emitente_nome = depois_de(plano, &["PRESTADOR / FORNECEDOR"])
        .and_then(|bloco| entre(bloco, "Nome / Nome Empresarial ", " Município"))
        .and_then(|n| texto_curto(n, 200));
    dados.emitente_documento = documento_da_chave(&chave[9..23]);
    dados.chave_acesso = Some(chave);
    avisar_faltas(&mut dados);
    dados
}

#[cfg(test)]
#[path = "notas_fiscais_pdf_tests.rs"]
mod tests;
