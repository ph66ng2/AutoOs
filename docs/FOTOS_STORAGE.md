# Fotos das OS no Supabase Storage

Desde a migration `0075`, as fotos novas das OS (entrada, verificação e saída, tiradas na tela ou
enviadas pelo celular via QR) ficam no bucket **privado** `equipamento-imagens`. A coluna
`equipamento_imagens.storage_path` guarda só o caminho e os metadados ficam nas outras colunas:

```
equipamento-imagens/<empresa_id>/<equipamento_id>/<uuid>.jpg        foto nova
equipamento-imagens/<empresa_id>/<equipamento_id>/legado-<id>-<sha>.jpg   foto antiga migrada
```

Até a `0075`, cada foto ia inteira para `storage_path` como data URI (`data:image/jpeg;base64,…`,
cerca de 250 KB por foto). Essas linhas continuam valendo e são exibidas como antes.

## Como funciona

O app desktop fala com o PostgreSQL direto, e os perfis do AutoOS não são usuários do Supabase
Auth. Por isso as policies de `storage.objects` não enxergam perfil nem permissão. E nenhuma chave
do Supabase fica no computador.

1. O comando do app confere sessão, empresa ativa e equipamento, com as mesmas regras de hoje para
   as linhas de `equipamento_imagens`.
2. O app gera um tíquete aleatório de 32 bytes e grava no banco só o SHA-256 dele
   (`public.autoos_fotos_emitir_tiquete`). O banco recusa equipamento de outra empresa e caminho
   fora de `equipamento-imagens/<empresa>/<equipamento>/`. O tíquete vale por 5 minutos, é de uso
   único e fica preso à operação (`GRAVAR` com um caminho, `LER` ou `APAGAR`).
3. O app chama a Edge Function `fotos-equipamento` com o tíquete no cabeçalho `x-autoos-tiquete`.
   A função é a única com a chave de serviço. Ela consome o tíquete
   (`public.autoos_fotos_usar_tiquete`, só para `service_role`) e só então grava, assina URL de
   leitura (10 minutos) ou apaga exatamente os caminhos permitidos. `APAGAR` só remove caminhos
   que nenhuma linha de `equipamento_imagens` usa mais.
4. Para exibir, o app baixa pela URL assinada e entrega à tela uma data URI em `url_exibicao`
   (cache em memória: o conteúdo de um caminho nunca muda). A tela, o PDF e "Exportar imagem" usam
   `url_exibicao ?? storage_path`. Nada muda no CSP do app.

O projeto Supabase é deduzido do usuário Supavisor da conexão (`postgres.<ref>` →
`https://<ref>.supabase.co`). `AUTOOS_SUPABASE_URL` substitui esse valor em homologação e testes.
Sem Supavisor (PostgreSQL local), o app não tenta o Storage.

### Quando o Storage não responde

Se a função não estiver publicada, o tíquete falhar ou o upload der erro, a foto nova fica como
data URI, exatamente como antes da `0075`, e o log registra `FOTO_STORAGE_GRAVACAO_FALHOU`. Nada
para de funcionar. A rotina abaixo leva essas fotos para o Storage depois.

Salvar uma OS que já tem fotos antigas não as migra sozinho: o app reconhece o mesmo conteúdo
(SHA-256 do texto) e mantém a linha como está.

### Policies

- Bucket `equipamento-imagens` com `public = false`, limite de 3 MB, só `image/jpeg` e `image/png`.
- Policy **restritiva** `equipamento_imagens_privadas` em `storage.objects` para `anon` e
  `authenticated`: nenhuma leitura, gravação ou remoção nesse bucket, mesmo que exista outra
  policy permissiva genérica. Só a chave de serviço passa, e ela fica só nas Edge Functions.
- `autoos_privado.tiquetes_fotos_storage`: schema fora da API, RLS ligado e forçado, nada concedido
  a `PUBLIC`, `anon`, `authenticated` ou `service_role`.
- `autoos_fotos_emitir_tiquete`: só o dono (o papel do app). `autoos_fotos_usar_tiquete`: só
  `service_role`.

### Portal do cliente

`portal-cliente` passa a assinar (1 hora) as fotos do bucket privado da própria OS, em vez de montar
URL pública. Foto em data URI continua fora do portal, como já era (filtro da `0039`). Se a
assinatura falhar, o detalhe abre sem fotos.

## Ordem de ativação em produção

1. Aplicar a migration `0075` (`production-sqlx-migrations.yml`).
2. Publicar a função: *Publicar Edge Functions do portal* → disparo manual com
   `funcoes = fotos-equipamento`. Ela não entra no deploy automático.
3. Instalar a versão do app com esta mudança. A partir daí, fotos novas vão para o Storage.
4. Quando o Paulo mandar, migrar as fotos antigas (abaixo).

Antes da etapa 2, o app novo continua gravando data URI (é o comportamento de "Storage não
responde"). O portal publicado na master também funciona antes da `0075`: sem foto no bucket, não
há nada para assinar.

## Migrar as fotos antigas (só quando o Paulo mandar)

A rotina nunca roda sozinha: não está no startup, em migration nem no `production_migrate`. Ela
exige a `0075` aplicada e a função `fotos-equipamento` publicada.

```bash
# 1. Simulação (padrão): lista o que faria. Não envia nem altera nada.
DATABASE_URL='<url Supavisor Session de produção>' \
  cargo run --manifest-path src-tauri/Cargo.toml --bin migrar_fotos_storage

# 2. Execução
DATABASE_URL='<url Supavisor Session de produção>' \
  cargo run --manifest-path src-tauri/Cargo.toml --bin migrar_fotos_storage -- --executar

# Opcional: --limite 10 para ir aos poucos
```

Para cada linha com data URI:

1. decodifica e confere que é JPEG/PNG de até 3 MB (senão registra erro e não mexe na linha);
2. sobe para `legado-<id>-<início do sha256>.<ext>` (caminho determinístico);
3. baixa de volta pela URL assinada e compara o SHA-256 com o conteúdo do banco;
4. só então troca `storage_path` (e `tamanho_bytes` para o tamanho real), e só se a linha ainda
   tiver exatamente o texto lido (compare-and-swap pelo SHA-256).

O relatório sai em JSON (`encontradas`, `migradas`, `alteradas_no_meio`, `planejadas`, `erros`). A
saída é diferente de zero se houver erro. As fotos com erro ficam intactas no banco.

Repetir é seguro: linhas já migradas não são mais data URI, e uma execução interrompida entre o
upload e o UPDATE regrava o mesmo objeto no mesmo caminho. Nenhum conteúdo é apagado do banco antes
da verificação. Para voltar atrás, basta trocar `storage_path` pelo conteúdo antigo, se ele tiver
sido guardado num backup (`pg_dump`) feito antes.

## Testes

- `src-tauri/src/commands/fotos_storage_tests.rs`: regras puras (data URI, caminhos, projeto),
  fallback sem Storage, foto antiga que não migra sozinha, exibição de foto antiga. Com
  `AUTOOS_FOTOS_TEST_DATABASE_URL` (banco descartável com as migrations, ex.: o `test_autoos` do
  `ci_migrate`), também roda upload, exibição, apagar, tíquete de uso único e a migração completa
  contra uma Edge Function falsa que usa as funções SQL reais da `0075`.
- `src/public-status/fotos-equipamento-function.test.ts`: a Edge Function.
- `src/public-status/portal-cliente-function.test.ts`: fotos assinadas no portal.
- `src/lib/equipamento-imagem-utils.test.ts`: prévia de foto antiga e de foto no Storage.
