# PIN de cada perfil no banco

Estado: **PR 3 de 3** (limpeza do keyring com a flag ligada e regra nova no AGENTS.md; a flag continua **desligada** por padrão e ligá-la em produção depende do Paulo). Aprovado pelo Paulo em 16/12/2026 a partir do diagnóstico de 15/12/2026.

| PR | O que entra |
|----|-------------|
| 1 | Migration `0073`, `src-tauri/src/commands/pin_banco.rs`, uso das RPCs em `auth.rs` com a flag ligada, `test_pin_no_banco` |
| 2 | Migração silenciosa do keyring no primeiro uso certo, conflito entre computadores, mensagens (bloqueio com horário, sem PIN, sem banco). Sem migration; a flag continua desligada |
| 3 (este) | Com a flag ligada, nenhuma gravação de PIN no keyring; excluir perfil apaga o PIN local; keyring só como origem da migração e volta da flag; regra nova no AGENTS.md. Sem migration |

## Flag

`configuracoes_sistema.pin_no_banco` (`BOOLEAN NOT NULL DEFAULT false`), global (decisão pendente do Paulo; por empresa exigiria a migration `0075`) como o bloqueio por inatividade: a tabela é a linha única de configuração e o PIN precisa valer igual em todos os computadores. Uma flag por empresa permitiria uma instalação com metade dos perfis no keyring e metade no banco.

- **Desligada:** PIN no keyring e contador de tentativas em memória, como antes. O app deixa os registros de PIN do banco intocados.
- **Ligada:** desbloqueio, troca de perfil, confirmação do administrador (lotes, editar e excluir perfil), troca de PIN, criação de perfil com PIN, matrícula, primeiro acesso/reset por código e "Esqueci minha senha" usam só o banco. O status e a lista da Equipe leem "tem PIN" do banco. **Sem banco não há desbloqueio** e não há volta ao keyring. Um perfil que ainda não tem PIN no banco, mas tem PIN neste computador, aparece com PIN e migra no primeiro uso (abaixo). Ligar a flag em produção só com o ok do Paulo.

Versões antigas do app ignoram a flag e continuam no keyring.

## Verificador

O PIN nunca chega ao banco em texto puro e o hash nunca volta ao app.

1. **Definir:** o app gera um PHC Argon2id novo (`$argon2id$v=19$m=19456,t=2,p=1$<sal>$<hash>`, o mesmo formato do keyring). O banco guarda o prefixo público (`argon2_parametros`: algoritmo, custos e sal) e `pin_hash = crypt(<hash>, gen_salt('bf', 10))` (pgcrypto). O `<hash>` do Argon2 não é gravado.
2. **Verificar:** o app lê o prefixo (`autoos_pin_status`), recalcula o Argon2 do PIN digitado e envia só o `<hash>` calculado (a "prova") para `autoos_pin_verificar`, que compara com o bcrypt em tempo constante, conta a tentativa e devolve `CERTO`, `ERRADO`, `BLOQUEADO`, `SEM_PIN` ou `DESATUALIZADO` (o PIN mudou depois da leitura do prefixo; não conta tentativa e o app relê uma vez).
3. **Migrar (PR 2):** `autoos_pin_migrar_hash` recebe o PHC que já está no keyring e grava só se o perfil ainda não tem PIN no banco (o primeiro vence). Não precisa do PIN.

Por que assim:

- O Postgres do Supabase não tem Argon2. Verificar Argon2 no servidor exigiria Edge Function. Com o Argon2 calculado no app e o bcrypt no banco, a decisão e o contador ficam no servidor e os hashes Argon2 dos keyrings podem ser migrados sem pedir o PIN.
- Não é a opção "hash no cliente vira senha": a prova não está guardada em lugar nenhum. Quem obtém a tabela tem só o bcrypt e o sal, e cada palpite custa Argon2 + bcrypt.
- O PIN em texto puro não passa pelo banco, então não aparece em log de instrução nem em parâmetro de RPC.
- O espaço de PINs é pequeno (10^4 a 10^8). A proteção real é o limite de tentativas no servidor e a tabela fora do alcance da API.

**Pepper:** não usado. Ele ficaria no mesmo banco e seria lido pelo mesmo papel que lê a tabela (o papel do app, que também aplica as migrations), e iria junto em qualquer backup. Não protege contra quem tem a credencial do banco, que já pode redefinir PIN pela recuperação.

**SHA-256 legado:** recusado pela migração (o formato é conferido no banco). Um SHA-256 de 4 a 8 dígitos, sem sal ou com sal fixo no código, se reverte em segundos, e não cabe no esquema acima. O app já regrava o hash em Argon2 no desbloqueio certo (`upgrade_pin_hash_if_legacy`), e o PR 2 só migra depois disso.

## Migração silenciosa (PR 2)

Com a flag ligada, toda conferência de PIN (desbloqueio, troca de perfil, confirmação do administrador em lote, editar/excluir perfil, PIN atual na troca do próprio PIN) passa por `conferir_pin_no_banco` (`auth.rs`):

1. **Perfil com PIN no banco:** confere só no servidor (`autoos_pin_verificar`). O keyring não decide nada.
2. **Perfil sem PIN no banco, com PIN neste computador:** o PIN digitado é conferido contra o keyring (contador em memória, como antes, porque ainda não há linha no banco). Se confere, o PHC vai ao banco por `autoos_pin_migrar_hash` (origem `MIGRADO`, contador zerado, auditoria `PIN_DB_MIGRADO` gravada pela RPC) e o servidor confirma o PIN antes de abrir a sessão. A pessoa entra normalmente. Hash SHA-256 legado ou Argon2 fora dos custos aceitos: o app gera um Argon2id novo do PIN conferido, regrava no keyring (como `upgrade_pin_hash_if_legacy`; falha ao regravar não impede a migração) e envia esse.
3. **O primeiro vence:** se outro computador migrou antes (a RPC responde `EXISTENTE`), o PIN é conferido no servidor. Se o servidor recusa e o PIN digitado é o deste computador, a mensagem é de conflito (abaixo) e a tentativa conta no bloqueio. Nunca se desbloqueia pelo keyring com a flag ligada.
4. **Sem PIN no banco nem neste computador:** o caminho é o código do administrador ("Ativar neste computador"). O PIN criado com o código (`autoos_pin_redefinir_com_codigo`) vale em todos os computadores.

O keyring fica **intacto**: as leituras desta fase não apagam nada (nem o PIN órfão de um ID reaproveitado, que só é ignorado). Ver "Limpeza (PR 3)". Status, tela de entrar (`preparar_desbloqueio`) e lista da Equipe mostram com PIN quem tem PIN no banco **ou** ainda só neste computador; o cofre só é lido para os perfis sem PIN no banco. Cofre travado não impede quem já tem PIN no banco; o aviso do cofre aparece para quem ainda depende do PIN local e oferece acesso pelo código do administrador.

### O que a pessoa vê

| Caso | Mensagem |
|------|----------|
| Flag desligada | Exatamente como antes (keyring, contador em memória). |
| Primeiro uso com o PIN deste computador | Nada novo: entra normalmente. |
| PIN deste computador diferente do que já está no banco | "O seu PIN mudou. Use o PIN cadastrado no outro computador ou peça ao administrador um código de acesso e escolha “Esqueci meu PIN: tenho um código do administrador”." (auditoria `PIN_DB_CONFLITO_LOCAL`) |
| Sem PIN em lugar nenhum | "Este perfil ainda não tem PIN cadastrado. Peça ao administrador um código de acesso e use "Ativar neste computador" para criar o PIN. Ele vai valer em todos os computadores." |
| Cofre travado com o PIN ainda só neste computador | "Não foi possível consultar o PIN guardado neste computador. Desbloqueie o cofre de senhas do sistema e tente de novo, ou peça ao administrador um código de acesso." |
| Bloqueio | "Muitas tentativas inválidas. Tente novamente em N minuto(s), às HH:MM." (horário do computador da pessoa) |
| Sem banco | "Sem conexão com o banco, não foi possível conferir o PIN. Verifique a conexão e tente de novo." |

## Limpeza (PR 3)

Com a flag **ligada**, o keyring do PIN deixa de ser fonte de verdade e vira só leitura:

- **Removido:** a última gravação de PIN no keyring com a flag ligada. Na migração de um SHA-256 legado (ou Argon2 fora dos custos aceitos), o app gera um Argon2id novo do PIN conferido e o envia ao banco **sem regravar o keyring** (antes ele regravava). Todos os outros comandos já gravavam só no banco desde o PR 1.
- **Novo:** excluir um perfil com a flag ligada apaga também a entrada dele no keyring deste computador (a linha do banco sai em cascata). Sem perfil, ela não serve para migrar nem para voltar a flag. A remoção espera no máximo 3 s pelo cofre; se falhar, fica só o órfão, que nenhuma leitura usa.
- **Mantido:** a leitura do keyring para os perfis ainda **sem** PIN no banco (migração silenciosa e status "com PIN"), e para escolher a mensagem de conflito quando o banco recusa o PIN. Depois que o perfil tem PIN no banco, apagar ou trocar a entrada local não muda nada: vale o banco.
- **Não apagado de propósito:** a entrada do keyring de um perfil já migrado. Ela é o plano de volta: se a flag for desligada (bug, rede, decisão do Paulo), o app volta ao keyring, e quem tem PIN exigido precisa encontrar o PIN lá. Apagar depois da confirmação no banco trancaria essas pessoas na volta, inclusive o administrador, que teria de usar a recuperação com as credenciais do banco. Versões antigas do app, que ignoram a flag, também leem só o keyring. O custo é o hash Argon2 continuar no cofre do computador como já estava antes; ele não é lido para decidir nada com a flag ligada.

Com a flag **desligada**, nada mudou: keyring, contador em memória, regravação do legado em Argon2 no desbloqueio certo e remoção do PIN local ao excluir perfil, como antes do PR 1.

Na volta da flag, o keyring tem o PIN que a pessoa tinha **antes** da migração. Uma troca, reset ou recuperação feita no banco com a flag ligada não volta para o keyring; quem trocou o PIN nesse período usa o antigo ou pede um código ao administrador.

**Depois (fora destes 3 PRs):** quando a flag estiver ligada em produção e todos os computadores tiverem migrado (`autoos_pin_perfis_com_pin` cobre todos os perfis com `pin_required`), um PR à parte pode remover o código do keyring para PIN, a flag e as entradas locais.

## Tentativas e bloqueio

5 erros seguidos bloqueiam o perfil por 15 minutos em todos os computadores (`tentativas_falhas`, `bloqueado_ate`, linha travada com `FOR UPDATE`). Durante o bloqueio nem o PIN certo passa. Vencido o bloqueio, a contagem recomeça. Sucesso, troca, reset e recuperação zeram o contador. A conferência do PIN atual na troca de PIN e a confirmação do administrador em lotes, na emissão de códigos, na edição e na exclusão de perfil também contam. Antes da migração (perfil ainda sem linha no banco) vale o contador em memória deste computador.

O limite da prova de credenciais do banco (`TENTATIVAS_CREDENCIAIS_BANCO`) continua em memória: ele é por instalação e não é de perfil.

## Reset pelo administrador

Reaproveita `codigos_primeiro_acesso` (0041): o administrador gera o código como hoje (`gerar_codigo_primeiro_acesso`), o app confere o código (hash Argon2 e contagem de palpites no banco, como hoje) e `autoos_pin_redefinir_com_codigo` consome o código e grava o PIN novo na mesma instrução (origem `RESET`). O código vale uma vez, expira em 24 h e é revogado depois de 5 palpites errados. O administrador nunca conhece o PIN.

## Banco

Tabela `autoos_privado.pins_perfil` (schema fora da API do Supabase):

`profile_id` (PK; FK composta `(profile_id, empresa_id)` → `security_profiles(id, empresa_id)` `ON DELETE CASCADE`), `empresa_id`, `argon2_parametros`, `pin_hash`, `algoritmo` (`ARGON2ID_BCRYPT_V1`), `origem` (`DEFINIDO`, `MIGRADO`, `RESET`, `RECUPERACAO`), `pin_versao`, `tentativas_falhas`, `bloqueado_ate`, `ultimo_sucesso_em`, `criado_em`, `atualizado_em`, `atualizado_por_profile_id`.

- RLS ligado e nenhuma política: só o dono (o papel do app) passa. `REVOKE ALL` de `PUBLIC`, `anon`, `authenticated` e `service_role` na tabela e no schema.
- RPCs `SECURITY DEFINER` com `search_path` fixo começando por `pg_catalog` (`pg_catalog, extensions, public` onde o pgcrypto é usado, para o `extensions` do Supabase vir antes do `public`), `EXECUTE` revogado de `PUBLIC`/`anon`/`authenticated`/`service_role` e concedido só ao papel que aplica as migrations: `autoos_pin_status`, `autoos_pin_perfis_com_pin`, `autoos_pin_verificar`, `autoos_pin_definir`, `autoos_pin_migrar_hash`, `autoos_pin_redefinir_com_codigo`. Nenhuma devolve hash.
- Isolamento: toda RPC recebe `empresa_id` e só enxerga o perfil daquela empresa. Perfil de outra empresa e perfil inexistente dão a mesma resposta.
- Auditoria em `security_audit_log`, gravada pela própria RPC na mesma transação, sem PIN nem hash: `PIN_DB_DEFINIDO`, `PIN_DB_ALTERADO`, `PIN_DB_MIGRADO`, `PIN_DB_MIGRACAO_IGNORADA`, `PIN_DB_RESET_CODIGO`, `PIN_DB_RESET_FALHOU`, `PIN_DB_RECUPERADO`, `PIN_DB_FALHA`, `PIN_DB_BLOQUEADO`. Os eventos que o Rust já registrava (`UNLOCK_FAILED`, `PIN_CHANGED`, `ACCESS_CODE_REDEEMED`…) continuam.

## Riscos conhecidos

- A credencial do banco do app (recuperável do instalador, como hoje) é dona da tabela. Quem a tem consegue ler os bcrypts e redefinir PIN. Isso já valia antes (recuperação via credenciais do banco), e o bcrypt sobre o Argon2 encarece a força bruta offline.
- Antes da primeira migração só existe contador local. Uma vez que o PIN está no banco, as tentativas passam a contar entre máquinas.
- Um prefixo adulterado na tabela poderia fazer o app gastar memória. O banco e o app aceitam só Argon2id v19 com `m` de 19456 a 262144 KiB, `t` de 2 a 10 e `p` de 1 a 8.

## Testes

`cargo run --manifest-path src-tauri/Cargo.toml --bin test_pin_no_banco` (Postgres com senha; keyring em memória, roda no CI): definir/verificar, contagem, bloqueio entre dois pools, sucesso zera, isolamento, migração "primeiro vence", nenhuma RPC devolve hash, reset por código, recuperação, comandos do app com a flag ligada, RLS/REVOKE para `anon`/`authenticated` e flag desligada sem efeito. PR 2: migração silenciosa na troca de perfil e no desbloqueio (origem `MIGRADO`, keyring intacto), SHA-256 legado, conflito entre duas "máquinas" (a tentativa conta), reset por código valendo nas duas, sem PIN em lugar nenhum, acesso pelo PIN do banco com cofre indisponível, bloqueio central somando troca do próprio PIN e PIN do administrador ao editar/excluir perfil, e sem banco (o pool do app é fechado no último cenário). PR 3: a migração do SHA-256 legado não regrava o keyring; depois de migrado, apagar a entrada local ou gravar outro PIN nela não muda nada (vale o banco, o outro PIN dá conflito e conta tentativa); excluir perfil com a flag ligada apaga o PIN local; desligar a flag de volta encontra o keyring como estava (o PIN de antes vale, a tabela não muda) e religar faz valer o banco de novo.
