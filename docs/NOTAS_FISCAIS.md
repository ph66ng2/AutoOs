# Notas fiscais

Desde a migration `0076`, o financeiro anexa as notas fiscais (PDF e/ou XML) dentro do AutoOS em
vez de guardá-las em pastas do Windows. Encomendado pelo Paulo em 17/12/2026.

- **Menu › Gestão › Notas fiscais** (`/notas-fiscais`, `src/pages/NotasFiscais.tsx`): lista da
  empresa com busca (número, chave, emitente, CNPJ/CPF, cliente, observação ou `OS 12`), período de
  emissão, paginação de 10, anexar, abrir, baixar e apagar.
- **Aba "Notas fiscais" no detalhe da OS** (`NotasFiscaisDaOs`): ao lado de Orçamento, Verificação,
  Fotos, Histórico e Comunicação. Lista as notas daquela OS e anexa já vinculada a ela (e ao cliente
  da OS). Foi o lugar mais natural: o detalhe da OS já organiza tudo da OS em abas.

Uma nota pode estar vinculada a uma OS e/ou a um cliente (os dois opcionais na tela do menu) e
tem no máximo dois arquivos: o PDF e o XML da mesma nota.

## Quem vê e quem mexe

| Ação | Regra (backend) | Perfis-modelo |
|---|---|---|
| Ver lista, aba da OS, abrir e baixar | `VIEW_EXPENSES` (Consultar despesas) | Financeiro, Administrador |
| Anexar e apagar | `VIEW_EXPENSES` **e** `FINANCIAL_ACTIONS` | Financeiro, Administrador |

- Quem vê segue a regra que o app já usa para faturamento: Finanças, o faturado do cliente e o valor
  do estoque dependem de `VIEW_EXPENSES`.
- `FINANCIAL_ACTIONS` sozinha não basta porque o modelo **Técnico** também a tem. Exigir as duas
  deixa exatamente Financeiro e Administrador (o papel `ADMIN` passa em tudo).
- Nenhuma permissão nova: uma chave nova de permissão em `security_profiles` já quebrou a lista de
  perfis de versões antigas do app (trava da 0.5.6), e as duas existentes resolvem o caso. Por isso
  não há passo novo no tour nem migration de permissões; só os textos de "Consultar despesas"
  mencionam as notas.
- Toda leitura e escrita usa a empresa do perfil da sessão. Anexar e apagar pedem PIN na tela e o
  backend confere de novo (`exigir_gerencia` em `commands/notas_fiscais.rs`). A recusa é auditada
  (`PERMISSION_DENIED`).
- Apagar pede confirmação explícita e grava `NOTA_FISCAL_EXCLUIDA` em `security_audit_log`
  (número, chave, quantidade de arquivos). Anexar grava `NOTA_FISCAL_ANEXADA`.

## Dados

- `notas_fiscais`: empresa, pasta no bucket, OS e cliente opcionais (FKs compostas
  `(x_id, empresa_id)`; apagar a OS ou o cliente **desvincula** a nota com
  `ON DELETE SET NULL (coluna)`, nunca apaga a nota), tipo (`NFE`, `NFSE`, `OUTRO`), número,
  série, chave de acesso (44 dígitos; única por empresa), valor `NUMERIC(14,2)`, emissão,
  emitente, CNPJ/CPF, observação e quem anexou.
- `notas_fiscais_arquivos`: tipo (`PDF`/`XML`, um de cada por nota), `storage_path`, nome
  original, MIME, tamanho e SHA-256. **Nunca os bytes** (nem data URI, nem base64, nem o XML em
  coluna). Ao abrir, o app confere o SHA-256 do que veio do armazenamento.
- RLS ligado nas duas, sem policy (o app é o dono; `anon`/`authenticated` não veem nada) e gatilho
  `trg_avisar_mudanca` em `notas_fiscais` (a lista e a aba atualizam ao vivo).
- Requer PostgreSQL 15+ (`ON DELETE SET NULL (coluna)`); o Supabase e o CI (16) atendem.

### Por que não usar `public.autobo_nfes`

A tabela existe em produção, mas é do AutoBO (outro app, com o próprio `autobo_migrations`); nenhuma
migration ou código deste repositório a cria ou usa, e `3-NEXT_STEPS.md` trata notas do AutoBO como
domínio dele. Além disso ela não tem `empresa_id`, guarda o XML no banco (`xml_conteudo`), tem
`chave_acesso` única global, `status` amarrado a boletos do AutoBO e não existe nos bancos locais e
do CI (uma FK quebraria as migrations SQLx). O AutoOS tem as próprias tabelas e **não lê nem altera
`autobo_nfes`**. Uma integração futura (ex.: o AutoBO ler as notas do AutoOS) fica para um ADR.

## Armazenamento

Comandos e telas só conhecem a trait `ArmazenamentoNotas` (`commands/notas_fiscais_storage.rs`):
gravar, ler e apagar por caminho. Trocar o Supabase Storage por outro provedor (ex.: Cloudflare R2)
é escrever outra implementação e devolvê-la em `armazenamento_do_ambiente`; nada mais muda.

- `ArmazenamentoSupabase`: bucket privado `notas-fiscais` (10 MB, só `application/pdf`,
  `application/xml` e `text/xml`), policy **restritiva** `notas_fiscais_privadas` em
  `storage.objects` para `anon`/`authenticated`. Caminho
  `notas-fiscais/<empresa_id>/<pasta>/<uuid>.<pdf|xml>` (pasta e arquivo em UUID hexadecimal).
- `ArmazenamentoEmMemoria`: só nos testes.

Mesmo esquema de tíquetes das fotos (`docs/FOTOS_STORAGE.md`), sem nenhuma chave do Supabase no PC:

1. O comando confere sessão, permissão e empresa.
2. O app grava só o SHA-256 de um tíquete aleatório (`public.autoos_notas_emitir_tiquete`): 5
   minutos, uso único, preso à empresa, à operação e aos caminhos. O banco recusa caminho fora da
   pasta da empresa, `GRAVAR` em caminho já usado e `LER` de caminho que não é de um anexo da
   empresa.
3. A Edge Function **`notas-fiscais`** (separada da `fotos-equipamento`: bucket, tipos e limite
   próprios e publicação independente, sem risco para as fotos) consome o tíquete
   (`public.autoos_notas_usar_tiquete`, só `service_role`) e grava (sem upsert), assina URL de
   leitura (5 minutos) ou apaga só os caminhos que o banco já não usa. Confere o conteúdo antes de
   gastar o tíquete (`%PDF-` ou XML).
4. Abrir e baixar passam pelo Rust (URL assinada → bytes), como nas fotos: o CSP não muda. O PDF
   abre na prévia (blob no iframe); "Baixar" salva em `Documentos/AutoOS/NotasFiscais` sem
   sobrescrever nada e mostra a pasta. O XML só é baixado.

**Sem plano B no banco.** Ao anexar, os arquivos sobem primeiro; só então a nota é gravada numa
transação. Se o envio falhar, o que já subiu é apagado e nada vai para o banco; se o banco falhar
depois do envio, os arquivos enviados são apagados. A mensagem chega ao operador ("… Nada foi
salvo.") e ao log (`NOTA_FISCAL_STORAGE_GRAVACAO_FALHOU`, `NOTA_FISCAL_BANCO_FALHOU`). Fora do
Supabase (PostgreSQL local), anexar falha com aviso claro.

Ao apagar, a nota sai do banco primeiro e os arquivos depois. Se a limpeza do bucket falhar, o
arquivo sem dono fica só no bucket privado e vai para o log (`NOTA_FISCAL_STORAGE_LIMPEZA_FALHOU`).

## XML

`commands/notas_fiscais_xml.rs` (quick-xml, já presente no `Cargo.lock`):

- **NF-e** (`nfeProc/NFe/infNFe` ou `NFe/infNFe`, layout 4.00 e anteriores): número (`ide/nNF`),
  série, chave (atributo `Id="NFe…"` ou `protNFe/infProt/chNFe`, só se o DV módulo 11 conferir;
  senão aviso), valor (`total/ICMSTot/vNF`), emissão (`ide/dhEmi` ou `dEmi`), emitente
  (`emit/xNome` + CNPJ/CPF).
- **NFS-e do Padrão Nacional, melhor esforço** (`NFSe/infNFSe`): número (`nNFSe`), série e emissão
  da DPS, valor (`vServ`, senão `vLiq`), emitente. A chave de 50 dígitos da NFS-e não vai para
  `chave_acesso`. Falta validar com uma NFS-e real da BMI.
- Seguro: `<!DOCTYPE>` é recusado (sem DTD não há XXE nem "billion laughs"), só as cinco entidades
  do XML e referências numéricas, limite de 10 MB e de profundidade.
- Falha na leitura ou XML que não é nota vira **aviso** na tela; o operador preenche à mão.

## Passos de produção (nada disto foi feito pelo PR)

1. Aplicar a `0076` pelo workflow **Aplicar migrations SQLx na produção**
   (`production-sqlx-migrations.yml`). A migration cria tabelas, funções, o bucket e a policy.
2. Conferir no painel do Supabase: bucket `notas-fiscais` privado, 10 MB, três MIME; policy
   restritiva `notas_fiscais_privadas` em `storage.objects`.
3. Publicar a função: **Publicar Edge Functions do portal** → disparo manual com
   `funcoes = notas-fiscais` (ela não entra no deploy automático).
4. Instalar a versão do app com esta mudança.
5. Smoke test com um perfil Financeiro: anexar PDF + XML de uma NF-e real, conferir os campos,
   abrir o PDF, baixar o XML, achar pela busca e pela aba da OS, apagar e conferir a auditoria. Com
   um perfil Técnico: o item do menu e a aba não aparecem.

Antes do passo 3, anexar falha com "O armazenamento de notas recusou o pedido" e nada é gravado.

## Testes

- `src-tauri/src/commands/notas_fiscais_tests.rs`: parser (NF-e 4.00 anonimizada, layout antigo com
  `dEmi`, NFS-e, XML inválido, não-NF-e, chave com DV errado, XXE/DOCTYPE, tamanho), permissões por
  perfil-modelo, validação, armazenamento em memória e "falha do provedor não grava linha". Com
  `AUTOOS_NOTAS_TEST_DATABASE_URL` (banco descartável com as migrations), também a nota completa,
  empresa alheia e as funções de tíquete. Fixtures em `src-tauri/tests/fixtures/notas_fiscais/`.
- `src/public-status/notas-fiscais-function.test.ts`: a Edge Function.
- `src/lib/notas-fiscais.test.ts` e `src/pages/NotasFiscais.test.tsx`: regras da tela, lista,
  anexar com XML, aviso de XML não reconhecido, falha do armazenamento, apagar com PIN e
  confirmação, aba da OS.
