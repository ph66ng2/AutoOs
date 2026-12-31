//! CPF e CNPJ: normalização, dígitos verificadores, máscara e busca, num lugar só.
//!
//! CNPJ alfanumérico (IN RFB 2.229/2024): 14 posições, as 12 primeiras (raiz e filial) com 0–9 ou
//! A–Z e os 2 dígitos verificadores sempre numéricos. O CNPJ só de números é o caso particular de
//! sempre. CPF continua com 11 dígitos.
//!
//! Mesma regra em `src/lib/documento.ts`, em `supabase/functions/_shared/documento.ts` e na função
//! SQL `autoos_documento_normalizado` (0082).

use sqlx::{Postgres, QueryBuilder};

/// Valor de um caractere no cálculo dos DVs do CNPJ alfanumérico e da chave de acesso
/// (NT 2025.001 e IN RFB 2.229/2024): código ASCII − 48. Para dígitos dá o próprio dígito,
/// então a conta das chaves e CNPJs só numéricos não muda; "A" vale 17 e "Z" vale 42.
pub(crate) fn valor_ascii(c: u8) -> u32 {
    u32::from(c - b'0')
}

pub(crate) fn so_digitos_em(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

pub(crate) fn alfanumerico_em(b: &[u8]) -> bool {
    b.iter().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

/// DV módulo 11 com pesos 2 a 9 da direita para a esquerda (resto 0 ou 1 → 0).
pub(crate) fn dv_modulo_11(base: &[u8]) -> u32 {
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

/// Formato de CPF (11 dígitos), sem conferir os DVs.
pub fn tem_formato_cpf(documento: &str) -> bool {
    documento.len() == 11 && so_digitos_em(documento.as_bytes())
}

/// Formato de CNPJ (12 posições 0–9/A–Z e 2 dígitos), sem conferir os DVs.
pub fn tem_formato_cnpj(documento: &str) -> bool {
    let b = documento.as_bytes();
    b.len() == 14 && alfanumerico_em(&b[..12]) && so_digitos_em(&b[12..])
}

/// CNPJ já normalizado que usa letras (só existe no formato novo).
pub fn tem_letras(documento: &str) -> bool {
    documento.bytes().any(|c| c.is_ascii_uppercase())
}

/// CNPJ, numérico ou alfanumérico (IN RFB 2.229/2024), módulo 11 com o valor ASCII − 48 de cada
/// caractere. Recusa o de um caractere só repetido ("00000000000000").
pub fn cnpj_valido(cnpj: &str) -> bool {
    let b = cnpj.as_bytes();
    if !tem_formato_cnpj(cnpj) || b.iter().all(|&c| c == b[0]) {
        return false;
    }
    dv_modulo_11(&b[..12]) == valor_ascii(b[12]) && dv_modulo_11(&b[..13]) == valor_ascii(b[13])
}

/// CPF: 11 dígitos e os dois DVs módulo 11 (pesos 10..2 e 11..2).
pub fn cpf_valido(cpf: &str) -> bool {
    let b = cpf.as_bytes();
    if !tem_formato_cpf(cpf) || b.iter().all(|&c| c == b[0]) {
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

/// Tira o rótulo colado junto com o número ("CNPJ: 00.000.000/E08G-12").
fn sem_rotulo(valor: &str) -> &str {
    let valor = valor.trim_start();
    for rotulo in ["cnpj", "cpf"] {
        if let (Some(inicio), Some(resto)) = (valor.get(..rotulo.len()), valor.get(rotulo.len()..)) {
            if inicio.eq_ignore_ascii_case(rotulo)
                && !resto.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                return resto;
            }
        }
    }
    valor
}

/// CNPJ ou CPF como é guardado: sem pontuação, letras em maiúsculas ("12.ABC.345/01DE-35" →
/// "12ABC34501DE35").
pub fn documento_normalizado(valor: &str) -> String {
    sem_rotulo(valor)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// CPF (11 dígitos) ou CNPJ (14 posições, numérico ou alfanumérico), com os DVs conferidos.
pub fn documento_valido(documento: &str) -> bool {
    cpf_valido(documento) || cnpj_valido(documento)
}

/// CPF `000.000.000-00` ou CNPJ `00.000.000/E08G-12`; qualquer outro valor volta como veio.
pub fn formatar_documento(valor: &str) -> String {
    let d = documento_normalizado(valor);
    if tem_formato_cpf(&d) {
        format!("{}.{}.{}-{}", &d[..3], &d[3..6], &d[6..9], &d[9..])
    } else if tem_formato_cnpj(&d) {
        format!("{}.{}.{}/{}-{}", &d[..2], &d[2..5], &d[5..8], &d[8..12], &d[12..])
    } else {
        valor.to_string()
    }
}

/// Trecho de CPF/CNPJ contido numa busca, sem máscara e em maiúsculas; `None` quando o texto não
/// pode ser documento: tem outro caractere, menos de 3 posições, mais de 14 ou só letras.
pub fn trecho_de_documento(busca: &str) -> Option<String> {
    let so_documento = sem_rotulo(busca).chars().all(|c| {
        c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || matches!(c, '.' | '-' | '/')
    });
    let trecho = documento_normalizado(busca);
    (so_documento
        && (3..=14).contains(&trecho.len())
        && trecho.bytes().any(|c| c.is_ascii_digit()))
    .then_some(trecho)
}

/// Acrescenta ` OR <documento sem máscara> LIKE '%trecho%'` para cada expressão SQL, quando a busca
/// pode ser documento. As expressões são fixas do código, nunca texto do usuário.
pub(crate) fn push_ou_documento(
    query: &mut QueryBuilder<Postgres>,
    busca: &str,
    expressoes: &[&'static str],
) {
    let Some(trecho) = trecho_de_documento(busca) else {
        return;
    };
    for expressao in expressoes {
        query
            .push(" OR UPPER(REGEXP_REPLACE(COALESCE(")
            .push(*expressao)
            .push(", ''), '[^0-9A-Za-z]', '', 'g')) LIKE ")
            .push_bind(format!("%{trecho}%"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cnpj_confere_os_vetores_da_receita() {
        for valido in ["00000000E08G12", "12ABC34501DE35", "00000000000191", "11222333000181"] {
            assert!(cnpj_valido(valido), "{valido}");
            assert!(documento_valido(valido), "{valido}");
        }
        for errado in [
            "00000000E08G13",
            "00000000E08G22",
            "12ABC34501DE36",
            "00000000000192",
            "00000000000000",
            "00000000E08G1",
            "00000000E08G1A",
            "00000000e08g12",
            "",
        ] {
            assert!(!cnpj_valido(errado), "{errado}");
        }
    }

    #[test]
    fn cpf_continua_so_numerico() {
        assert!(cpf_valido("52998224725"));
        for errado in ["52998224724", "5299822472A", "11111111111", "ABC98224725"] {
            assert!(!documento_valido(errado), "{errado}");
        }
    }

    #[test]
    fn normaliza_mascara_minusculas_e_rotulo() {
        for entrada in ["00.000.000/E08G-12", " 00.000.000/e08g-12 ", "CNPJ: 00000000 e08g 12", "cnpj 00.000.000/E08G-12"] {
            assert_eq!(documento_normalizado(entrada), "00000000E08G12", "{entrada}");
        }
        // Raiz que começa com as mesmas letras não é rótulo.
        assert_eq!(documento_normalizado("CNPJ12340001"), "CNPJ12340001");
        assert_eq!(documento_normalizado("CPF 529.982.247-25"), "52998224725");
        assert_eq!(documento_normalizado("ção"), "O");
        // Letra fora do formato de CNPJ não é descartada: não pode virar o CPF 52998224725.
        for errado in ["529982247A25", "52998224725A", "529982247A2B5C", "00000000E08G1A"] {
            assert_eq!(documento_normalizado(errado), errado);
            assert!(!documento_valido(errado), "{errado}");
        }
    }

    #[test]
    fn formata_cpf_e_cnpj_com_ou_sem_letras() {
        assert_eq!(formatar_documento("00000000e08g12"), "00.000.000/E08G-12");
        assert_eq!(formatar_documento("11222333000181"), "11.222.333/0001-81");
        assert_eq!(formatar_documento("52998224725"), "529.982.247-25");
        assert_eq!(formatar_documento("123"), "123");
        // 14 posições com 11 números não é CPF.
        assert_eq!(formatar_documento("1A2B3C45678901"), "1A.2B3.C45/6789-01");
    }

    #[test]
    fn busca_reconhece_documento_com_letras_e_mascara() {
        assert_eq!(trecho_de_documento("00.000.000/e08g-12").as_deref(), Some("00000000E08G12"));
        assert_eq!(trecho_de_documento("e08g").as_deref(), Some("E08G"));
        assert_eq!(trecho_de_documento("11.222").as_deref(), Some("11222"));
        for texto in ["12", "Maria", "João 12", "(71) 9999", "a@b1.com", "Rua das Flores 1234"] {
            assert_eq!(trecho_de_documento(texto), None, "{texto}");
        }
    }

    #[test]
    fn busca_compara_o_documento_sem_mascara() {
        let mut query = QueryBuilder::<Postgres>::new("SELECT 1 WHERE (FALSE");
        push_ou_documento(&mut query, "00.000.000/e08g", &["documento", "cpf_cnpj"]);
        let sql = query.sql().as_str().to_string();
        assert_eq!(sql.matches("'[^0-9A-Za-z]'").count(), 2, "{sql}");
        assert!(sql.contains("$2"), "{sql}");

        let mut query = QueryBuilder::<Postgres>::new("X");
        push_ou_documento(&mut query, "Maria", &["documento"]);
        assert_eq!(query.sql().as_str().to_string(), "X");
    }
}
