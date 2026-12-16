# PIN de cada perfil no banco

Estado: **PR 1 de 3** (base no banco e no backend, atrás de uma flag **desligada**). Aprovado pelo Paulo em 16/12/2026 a partir do diagnóstico de 15/12/2026.

| PR | O que entra |
|----|-------------|
| 1 (este) | Migration `0073`, `src-tauri/src/commands/pin_banco.rs`, uso das RPCs em `auth.rs` com a flag ligada, `test_pin_no_banco` |
| 2 | Migração silenciosa do keyring no primeiro desbloqueio certo (`auth::migrar_pin_local_para_o_banco`), telas e avisos, ligar a flag |
| 3 | Remove o PIN do keyring e atualiza a regra "PIN nunca no banco" do AGENTS.md |

## Flag

`configuracoes_sistema.pin_no_banco` (`BOOLEAN NOT NULL DEFAULT false`), global como o bloqueio por inatividade: a tabela é a linha única de configuração e o PIN precisa valer igual em todos os computadores. Uma flag por empresa permitiria uma instalação com metade dos perfis no keyring e metade no banco.

- **Desligada:** nada muda. PIN no keyring, contador de tentativas em memória, tabela do banco vazia.
- **Ligada:** desbloqueio, troca de perfil, confirmação do administrador (lotes, editar e excluir perfil), troca de PIN, criação de perfil com PIN, matrícula, primeiro acesso/reset por código e "Esqueci minha senha" usam só o banco. O status e a lista da Equipe leem "tem PIN" do banco. **Sem banco não há desbloqueio** e não há volta ao keyring. Um perfil que ainda não tem PIN no banco fica como "sem PIN" (a migração é o PR 2), então a flag **não deve ser ligada em produção antes do PR 2**.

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

## Tentativas e bloqueio

5 erros seguidos bloqueiam o perfil por 15 minutos em todos os computadores (`tentativas_falhas`, `bloqueado_ate`, linha travada com `FOR UPDATE`). Durante o bloqueio nem o PIN certo passa. Vencido o bloqueio, a contagem recomeça. Sucesso, troca, reset e recuperação zeram o contador. A conferência do PIN atual na troca de PIN e a confirmação do administrador também contam (antes, a troca de PIN não contava).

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
- Um prefixo adulterado na tabela poderia fazer o app gastar memória. O banco e o app aceitam só Argon2id v19 com `m` de 19456 a 262144 KiB, `t` de 2 a 10 e `p` de 1 a 8.

## Testes

`cargo run --manifest-path src-tauri/Cargo.toml --bin test_pin_no_banco` (Postgres com senha e Secret Service desbloqueado): definir/verificar, contagem, bloqueio entre dois pools, sucesso zera, isolamento, migração "primeiro vence", nenhuma RPC devolve hash, reset por código, recuperação, comandos do app com a flag ligada, RLS/REVOKE para `anon`/`authenticated` e flag desligada sem efeito.
