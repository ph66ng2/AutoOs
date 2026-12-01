//! Passagem única pelo cofre de senhas do sistema.
//!
//! Cada `keyring::Entry::get_password()` abre, no Linux, uma conexão D-Bus nova com o
//! secret-service, negocia uma sessão criptografada e faz uma busca, para ler uma entrada só.
//! Com 17 perfis isso eram 17 conexões em cada status. Aqui uma passagem abre uma conexão, faz
//! uma busca por `service` e responde a todas as leituras e remoções do mesmo serviço.
//!
//! Compatibilidade: as entradas continuam sendo gravadas pelo `keyring` (2.3.3). A leitura segue
//! exatamente o que ele faz em `SsCredential::map_matching_items`: casa `service` e `username`,
//! aceita item sem `target` ou com `target = "default"` (o alvo de `Entry::new`), destrava item
//! travado antes de ler, devolve `NoEntry` sem item e `Ambiguous` com mais de um, e converte os
//! erros com as funções do próprio `keyring`. Fora do Linux a passagem lê entrada por entrada com
//! `keyring::Entry`, pela mesma interface.

use std::collections::HashMap;

/// Leituras e remoções de entradas de um serviço dentro de uma passagem pelo cofre.
pub(crate) trait PassagemCofre {
    /// Igual a `Entry::new(servico, usuario).get_password()`.
    fn ler(&mut self, usuario: &str) -> Result<String, keyring::Error>;
    /// Igual a `Entry::new(servico, usuario).delete_password()`.
    fn apagar(&mut self, usuario: &str) -> Result<(), keyring::Error>;
}

/// Alvo usado por `keyring::Entry::new` (sem alvo explícito) no secret-service.
const ALVO_PADRAO: &str = "default";

/// Agrupa itens do cofre pelo `username`, mantendo só os que `Entry::new(servico, usuario)`
/// enxergaria: `target` ausente ou igual ao alvo padrão. Item sem `username` nunca casa.
pub(crate) fn agrupar_por_usuario<I>(itens: I) -> HashMap<String, Vec<usize>>
where
    I: IntoIterator<Item = (usize, HashMap<String, String>)>,
{
    let mut por_usuario: HashMap<String, Vec<usize>> = HashMap::new();
    for (indice, atributos) in itens {
        match atributos.get("target") {
            None => {}
            Some(alvo) if alvo == ALVO_PADRAO => {}
            Some(_) => continue,
        }
        if let Some(usuario) = atributos.get("username") {
            por_usuario.entry(usuario.clone()).or_default().push(indice);
        }
    }
    por_usuario
}

/// Abre uma passagem pelo cofre para `servico` e roda `trabalho` nela. Bloqueante: só chame de
/// dentro de `run_keyring_blocking` (nunca no worker async).
pub(crate) fn com_passagem<T>(servico: &str, trabalho: impl FnOnce(&mut dyn PassagemCofre) -> T) -> T {
    #[cfg(target_os = "linux")]
    {
        linux::com_passagem(servico, trabalho)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut passagem = PorEntrada { servico: servico.to_string() };
        trabalho(&mut passagem)
    }
}

/// Uma entrada por vez com `keyring::Entry` (Windows, macOS). Mesmo formato de código da passagem.
pub(crate) struct PorEntrada {
    pub(crate) servico: String,
}

impl PassagemCofre for PorEntrada {
    fn ler(&mut self, usuario: &str) -> Result<String, keyring::Error> {
        keyring::Entry::new(&self.servico, usuario)?.get_password()
    }

    fn apagar(&mut self, usuario: &str) -> Result<(), keyring::Error> {
        keyring::Entry::new(&self.servico, usuario)?.delete_password()
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{agrupar_por_usuario, PassagemCofre};
    use keyring::secret_service::{decode_error, delete_item, get_item_password, SsCredential};
    use secret_service::blocking::{Item, SecretService};
    use secret_service::EncryptionType;
    use std::collections::HashMap;

    /// Falha ao abrir a conexão ou buscar: toda leitura e remoção da passagem devolve o mesmo
    /// erro, como cada `Entry` devolveria sozinho. Nunca vira "sem entrada".
    struct PassagemComFalha {
        sem_acesso: bool,
        motivo: String,
    }

    impl PassagemComFalha {
        fn de(erro: keyring::Error) -> Self {
            let sem_acesso = matches!(erro, keyring::Error::NoStorageAccess(_));
            Self { sem_acesso, motivo: erro.to_string() }
        }

        fn erro(&self) -> keyring::Error {
            if self.sem_acesso {
                keyring::Error::NoStorageAccess(self.motivo.clone().into())
            } else {
                keyring::Error::PlatformFailure(self.motivo.clone().into())
            }
        }
    }

    impl PassagemCofre for PassagemComFalha {
        fn ler(&mut self, _usuario: &str) -> Result<String, keyring::Error> {
            Err(self.erro())
        }

        fn apagar(&mut self, _usuario: &str) -> Result<(), keyring::Error> {
            Err(self.erro())
        }
    }

    struct PassagemSecretService<'a> {
        /// Itens achados na busca única; `bool` = veio na lista de travados.
        itens: Vec<(&'a Item<'a>, bool)>,
        por_usuario: HashMap<String, Vec<usize>>,
    }

    impl<'a> PassagemSecretService<'a> {
        /// Mesmo critério de `map_matching_items(require_unique = true)` do keyring.
        fn unico(&self, usuario: &str) -> Result<usize, keyring::Error> {
            let indices = self.por_usuario.get(usuario).map(Vec::as_slice).unwrap_or(&[]);
            match indices {
                [] => Err(keyring::Error::NoEntry),
                [indice] => Ok(*indice),
                varios => {
                    let mut credenciais: Vec<Box<keyring::Credential>> = Vec::new();
                    for indice in varios {
                        let credencial = SsCredential::new_from_item(self.itens[*indice].0)?;
                        credenciais.push(Box::new(credencial));
                    }
                    Err(keyring::Error::Ambiguous(credenciais))
                }
            }
        }

        fn destravado(&self, indice: usize) -> Result<&'a Item<'a>, keyring::Error> {
            let (item, travado) = self.itens[indice];
            if travado {
                item.unlock().map_err(decode_error)?;
            }
            Ok(item)
        }
    }

    impl<'a> PassagemCofre for PassagemSecretService<'a> {
        fn ler(&mut self, usuario: &str) -> Result<String, keyring::Error> {
            let indice = self.unico(usuario)?;
            let item = self.destravado(indice)?;
            get_item_password(item)
        }

        fn apagar(&mut self, usuario: &str) -> Result<(), keyring::Error> {
            let indice = self.unico(usuario)?;
            let item = self.destravado(indice)?;
            delete_item(item)?;
            // Removido: uma nova leitura na mesma passagem responde "sem entrada".
            self.por_usuario.remove(usuario);
            Ok(())
        }
    }

    pub(super) fn com_passagem<T>(servico: &str, trabalho: impl FnOnce(&mut dyn PassagemCofre) -> T) -> T {
        // Só usa a conexão única quando o próprio keyring usaria o secret-service. Os binários de
        // integração trocam o backend por um em memória (`set_default_credential_builder`); aí a
        // passagem continua indo entrada por entrada pelo keyring. Montar a `Entry` não acessa o D-Bus.
        let usa_secret_service = keyring::Entry::new(servico, "autoos-passagem-sonda")
            .map(|entrada| entrada.get_credential().downcast_ref::<SsCredential>().is_some())
            .unwrap_or(false);
        if !usa_secret_service {
            return trabalho(&mut super::PorEntrada { servico: servico.to_string() });
        }
        // Mesmo mapeamento de erro do keyring: falha ao conectar é falha da plataforma.
        let ss = match SecretService::connect(EncryptionType::Dh) {
            Ok(ss) => ss,
            Err(erro) => {
                return trabalho(&mut PassagemComFalha::de(keyring::Error::PlatformFailure(Box::new(erro))));
            }
        };
        let busca = match ss.search_items(HashMap::from([("service", servico)])) {
            Ok(busca) => busca,
            Err(erro) => return trabalho(&mut PassagemComFalha::de(decode_error(erro))),
        };
        let itens: Vec<(&Item, bool)> = busca
            .unlocked
            .iter()
            .map(|item| (item, false))
            .chain(busca.locked.iter().map(|item| (item, true)))
            .collect();
        let mut atributos = Vec::with_capacity(itens.len());
        for (indice, (item, _)) in itens.iter().enumerate() {
            match item.get_attributes() {
                Ok(valor) => atributos.push((indice, valor)),
                Err(erro) => return trabalho(&mut PassagemComFalha::de(decode_error(erro))),
            }
        }
        let por_usuario = agrupar_por_usuario(atributos);
        let mut passagem = PassagemSecretService { itens, por_usuario };
        trabalho(&mut passagem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atributos(pares: &[(&str, &str)]) -> HashMap<String, String> {
        pares.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn agrupa_pelo_usuario_como_o_keyring_enxerga() {
        let grupos = agrupar_por_usuario(vec![
            (0, atributos(&[("service", "autoos"), ("username", "sensitive_access_profile_7"), ("target", "default"), ("application", "rust-keyring")])),
            // Item criado por outra ferramenta, sem target: o keyring também o enxerga.
            (1, atributos(&[("service", "autoos"), ("username", "sensitive_access_profile_12")])),
            // Outro alvo (coleção nomeada): Entry::new não enxerga.
            (2, atributos(&[("service", "autoos"), ("username", "sensitive_access_profile_7"), ("target", "outra")])),
            // Sem username nunca casa.
            (3, atributos(&[("service", "autoos"), ("target", "default")])),
            (4, atributos(&[("service", "autoos"), ("username", "sensitive_access_pin"), ("target", "default")])),
            (5, atributos(&[("service", "autoos"), ("username", "sensitive_access_profile_12"), ("target", "default")])),
        ]);
        assert_eq!(grupos.get("sensitive_access_profile_7"), Some(&vec![0]));
        assert_eq!(grupos.get("sensitive_access_profile_12"), Some(&vec![1, 5]));
        assert_eq!(grupos.get("sensitive_access_pin"), Some(&vec![4]));
        // O sufixo é comparado inteiro: o perfil 1 não herda a entrada do 12.
        assert!(grupos.get("sensitive_access_profile_1").is_none());
        assert_eq!(grupos.len(), 3);
    }

    /// Integração contra um secret-service REAL. Só roda com `AUTOOS_TESTE_COFRE_REAL=1` (use o
    /// keyring isolado do QA: `qf_keyring_up`). Usa um serviço de teste único e apaga o que cria;
    /// nunca toca no serviço "autoos".
    #[test]
    fn passagem_unica_le_o_mesmo_que_o_keyring_num_cofre_real() {
        if std::env::var("AUTOOS_TESTE_COFRE_REAL").ok().as_deref() != Some("1") {
            return;
        }
        let servico = format!("autoos-test-{}", uuid::Uuid::new_v4().simple());
        assert_ne!(servico, "autoos");
        let usuarios = ["sensitive_access_profile_1", "sensitive_access_profile_12", "sensitive_access_pin"];
        for (n, usuario) in usuarios.iter().enumerate() {
            keyring::Entry::new(&servico, usuario)
                .unwrap()
                .set_password(&format!("{{\"valor\":{n}}}"))
                .unwrap();
        }

        let resultado = std::panic::catch_unwind(|| {
            com_passagem(&servico, |passagem| {
                for (n, usuario) in usuarios.iter().enumerate() {
                    assert_eq!(passagem.ler(usuario).unwrap(), format!("{{\"valor\":{n}}}"));
                }
                assert!(matches!(passagem.ler("sensitive_access_profile_2"), Err(keyring::Error::NoEntry)));
                passagem.apagar("sensitive_access_profile_12").unwrap();
                assert!(matches!(passagem.ler("sensitive_access_profile_12"), Err(keyring::Error::NoEntry)));
                assert!(matches!(passagem.apagar("sensitive_access_profile_12"), Err(keyring::Error::NoEntry)));
            });
            // A remoção vale para o keyring também.
            assert!(matches!(
                keyring::Entry::new(&servico, "sensitive_access_profile_12").unwrap().get_password(),
                Err(keyring::Error::NoEntry)
            ));
            assert_eq!(
                keyring::Entry::new(&servico, "sensitive_access_profile_1").unwrap().get_password().unwrap(),
                "{\"valor\":0}"
            );
        });

        for usuario in usuarios {
            let _ = keyring::Entry::new(&servico, usuario).unwrap().delete_password();
        }
        com_passagem(&servico, |passagem| {
            for usuario in usuarios {
                assert!(matches!(passagem.ler(usuario), Err(keyring::Error::NoEntry)), "sobrou entrada de teste");
            }
        });
        if let Err(panico) = resultado {
            std::panic::resume_unwind(panico);
        }
    }
}
