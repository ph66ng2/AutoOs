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

Desde a `0077` (segunda parte):

- **NFC-e (modelo 65)** é lida como a NF-e e guardada com o tipo `NFCE`; a lista mostra
  "NFC-e 4321-2". Notas anexadas antes continuam `NFE` (a 0076 não guardou o modelo); corrija pela
  edição se precisar.
- **Acrescentar ou trocar arquivo** (⋯ › Arquivos): "Acrescentar XML" numa nota só com PDF (e
  vice-versa) ou "Trocar PDF/XML", sem apagar e recriar a nota.
- **Editar nota** (⋯ › Nota): tipo, número, série, chave, valor, emissão, emitente, CNPJ/CPF,
  OS, cliente e observação. Os arquivos mudam só por "Acrescentar/Trocar".

Quando um registro está sem PDF e sem XML, a coluna Arquivos mostra “—”.
Quem pode editar vê **Acrescentar arquivo** na linha e abre a inclusão de PDF.
Para incluir um XML, use **Acrescentar XML** no menu da nota.

## Quem vê e quem mexe

| Ação | Regra (backend) | Perfis-modelo |
|---|---|---|
| Ver lista, aba da OS, abrir e baixar | `VIEW_EXPENSES` (Consultar despesas) | Financeiro, Administrador |
| Anexar, editar, acrescentar/trocar arquivo e apagar | `VIEW_EXPENSES` **e** `FINANCIAL_ACTIONS` | Financeiro, Administrador |

- Quem vê segue a regra que o app já usa para faturamento: Finanças, o faturado do cliente e o valor
  do estoque dependem de `VIEW_EXPENSES`.
- `FINANCIAL_ACTIONS` sozinha não basta porque o modelo **Técnico** também a tem. Exigir as duas
  deixa exatamente Financeiro e Administrador (o papel `ADMIN` passa em tudo).
- Nenhuma permissão nova: uma chave nova de permissão em `security_profiles` já quebrou a lista de
  perfis de versões antigas do app (trava da 0.5.6), e as duas existentes resolvem o caso. Por isso
  não há passo novo no tour nem migration de permissões; só os textos de "Consultar despesas"
  mencionam as notas.
- Toda leitura e escrita usa a empresa do perfil da sessão. Anexar, editar, acrescentar/trocar
  arquivo e apagar pedem PIN na tela e o backend confere de novo (`exigir_gerencia` em
  `commands/notas_fiscais.rs`; um teste trava que todo comando que muda a nota começa por ela). A
  recusa é auditada (`PERMISSION_DENIED`).
- Apagar pede confirmação explícita e grava `NOTA_FISCAL_EXCLUIDA` em `security_audit_log`
  (número, chave, quantidade de arquivos). Anexar grava `NOTA_FISCAL_ANEXADA`; editar,
  `NOTA_FISCAL_EDITADA` (campos alterados); acrescentar e trocar arquivo,
  `NOTA_FISCAL_ARQUIVO_ACRESCENTADO` e `NOTA_FISCAL_ARQUIVO_TROCADO` (tipo e campos atualizados).

## Dados

- `notas_fiscais`: empresa, pasta no bucket, OS e cliente opcionais (FKs compostas
  `(x_id, empresa_id)`; apagar a OS ou o cliente **desvincula** a nota com
  `ON DELETE SET NULL (coluna)`, nunca apaga a nota), tipo (`NFE`, `NFCE`, `NFSE`, `OUTRO`),
  número, série, chave de acesso (44 posições; na NFS-e, 50 posições do Padrão Nacional, com
  letras; única por empresa), valor `NUMERIC(14,2)`, emissão,
  emitente, CNPJ/CPF (sem pontuação, em maiúsculas; ver "CNPJ alfanumérico"), observação, quem anexou e `campos_do_xml` (0077, ver abaixo).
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

### Campos do XML × campos editados à mão (0077)

`campos_do_xml` guarda quais campos têm o valor do XML atual. A regra (`mesclar_xml`):

| Situação | O que acontece |
|---|---|
| Anexar com XML | Conta como "do XML" o campo salvo igual ao do XML. O que o operador mudou antes de salvar é "à mão". |
| Anexar só com PDF | Nada é "do XML". |
| Editar um campo | O campo sai de `campos_do_xml` e passa a ser "à mão". |
| Acrescentar ou trocar o XML | Campo "do XML" ou vazio recebe o valor do XML novo. Campo "à mão" fica e a tela avisa se o XML diz outra coisa. Campo que o XML novo não traz fica como está. |
| Tipo | Sempre segue o XML reconhecido (o XML diz o que a nota é). |

Assim, acrescentar o XML numa nota digitada à mão só completa o que falta e aponta divergências; quem
decide é o operador, pela edição. XML não reconhecido é guardado do mesmo jeito, os campos não mudam
e a tela avisa.

A edição leva `versao` (o `atualizado_em` que a tela mostrou). Se outro computador mudou a nota
depois, a edição é recusada ("Esta nota foi alterada em outro computador…") em vez de sobrescrever.
"Acrescentar/Trocar PDF ou XML" leva a mesma `versao`, conferida antes do envio e de novo com a nota
travada: se dois computadores trocam o mesmo arquivo, o segundo é recusado em vez de apagar a troca
que o primeiro acabou de fazer (e que ele nem viu). E o resultado da mescla do XML passa pela mesma
validação da edição antes de gravar: se o XML deixaria a nota inconsistente (XML de NFC-e sobre uma
chave de NF-e digitada à mão, por exemplo), nada é gravado e a tela diz o que corrigir em "Editar
nota".
A vinculação segue a regra do anexo: com OS e sem cliente, usa o cliente da OS; OS ou cliente de
outra empresa e chave de outra nota da empresa são recusados.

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

**Acrescentar ou trocar arquivo** segue a mesma ordem: o arquivo novo sobe para um caminho novo
na pasta da nota; numa transação, o anexo antigo do mesmo tipo (se for troca) sai do banco, o novo
entra e os campos são mesclados. Falha no envio ou no banco: o que subiu é apagado e nada muda. O
arquivo antigo só sai do bucket depois do commit (o tíquete `APAGAR` só libera caminho que o banco
já não usa); se essa limpeza falhar, fica no log (`NOTA_FISCAL_STORAGE_LIMPEZA_FALHOU`). A Edge
Function não mudou: ela já grava em caminho novo, sem upsert.

Ao apagar, a nota sai do banco primeiro e os arquivos depois. Se a limpeza do bucket falhar, o
arquivo sem dono fica só no bucket privado e vai para o log (`NOTA_FISCAL_STORAGE_LIMPEZA_FALHOU`).

## PDF (preencher sem XML)

`commands/notas_fiscais_pdf.rs` (biblioteca `pdf-extract`, MIT; comando `ler_pdf_nota_fiscal`,
mesma permissão de anexar). Ao anexar **só o PDF**, o formulário vem preenchido; com o XML junto,
o PDF nem é lido (o XML manda). Tirando o XML, o PDF que ficou preenche. Os campos que vieram do PDF
contam como digitados (`campos_do_xml` vazio): acrescentando o XML depois, o que ele trouxer igual
passa a contar como do XML, e o que for diferente fica com aviso, como qualquer campo digitado.

- **Da chave de acesso (certo, tem DV):** tipo, número, série, chave e CNPJ/CPF do emitente. No
  DANFE a chave vem em 11 grupos de 4 (com letras se o CNPJ for alfanumérico); no DANFSe, as 50
  posições inteiras.
- **Do texto, pelos rótulos do leiaute oficial (conferir):** valor (`VALOR TOTAL DA NOTA`; no
  DANFSe, `VALOR DA OPERAÇÃO / SERVIÇO`; no cupom NFC-e, `Valor a Pagar`), emissão (`DATA DE
  EMISSÃO`; no DANFSe, `DATA E HORA DA EMISSÃO DA NFS-e`) e emitente (canhoto `RECEBEMOS DE … OS
  PRODUTOS`; no DANFSe, o primeiro `Nome / Nome Empresarial`, que é o do prestador). O que não for
  achado vira aviso ("Não encontrei no PDF: …"). O cupom NFC-e não tem canhoto: o emitente fica
  para a pessoa.
- Conferido com o DANFE e o DANFSe reais das notas 266 e 49 (dez/2026): todos os campos iguais aos
  do XML. O cupom NFC-e foi testado só com texto montado (não havia PDF real).
- **PDF escaneado** (só imagem) não tem texto: nada é preenchido e a tela avisa. Não há OCR.
- **Rápido:** lê só a primeira folha quando ela basta (no DANFE, chave, valor, emissão e canhoto
  ficam na folha 1; o DANFSe tem uma folha só) e lê o PDF inteiro se a chave não estiver nela.
  Medido em release: DANFE real 4 ms, DANFSe real 6 ms, DANFE de 30 folhas 11 ms (lendo tudo eram
  114 ms). O custo é a extração do texto (`pdf-extract`), cerca de 4 ms por folha.
- **Seguro:** o PDF já chega limitado a 10 MB; a extração roda fora da thread do app, com prazo de
  15 s, e dentro de `catch_unwind` (a biblioteca pode entrar em pânico com PDF malformado: vira
  aviso, não derruba o app). Nada do PDF é gravado além do próprio arquivo no Storage.
- "Acrescentar PDF" numa nota já salva não mexe nos dados dela (os campos já foram conferidos).

## XML

`commands/notas_fiscais_xml.rs` (quick-xml, já presente no `Cargo.lock`):

- **NF-e e NFC-e** (`nfeProc/NFe/infNFe` ou `NFe/infNFe`, layout 4.00 e anteriores; os dois
  modelos têm o mesmo leiaute): número (`ide/nNF`), série, chave (atributo `Id="NFe…"` ou
  `protNFe/infProt/chNFe`, só se o DV módulo 11 conferir; senão aviso), valor
  (`total/ICMSTot/vNF`), emissão (`ide/dhEmi` ou `dEmi`), emitente (`emit/xNome` + CNPJ/CPF). O tipo
  sai de `ide/mod` (55 → `NFE`, 65 → `NFCE`); sem ele, das posições 21–22 da chave. Se `ide/mod` e a
  chave discordarem, vale o `ide/mod` e a tela avisa. Na tela e no backend, tipo NF-e com chave de
  modelo 65 (ou NFC-e com 55) é recusado.
- **NFS-e do Padrão Nacional** (`NFSe/infNFSe`). **Salvador emite no Padrão Nacional** (ADN):
  conferido com uma NFS-e real da BMI (versão 1.02, Emissor Nacional, dez/2026; não é o padrão
  municipal ABRASF). Lê número (`nNFSe`), série e emissão da DPS (`infDPS/serie`, `infDPS/dhEmi`),
  valor (`vServPrest/vServ`, senão `vLiq`), emitente (`infNFSe/emit`: `xNome` + CNPJ/CPF) e a
  **chave de 50 posições** do atributo `Id="NFS…"` da `infNFSe`.
  - A chave **tem letras**: a nota real termina em `…70000IXON8`. Estrutura: município (7) ·
    ambiente gerador (1) · tipo de inscrição (1) · CNPJ/CPF (14, com letras por causa do CNPJ
    alfanumérico) · número da NFS-e (13) · ano e mês (4) · código e DV (10). É conferida por essa
    estrutura (`chave_nfse_valida`), não por módulo 11: o DV da NFS-e não é reproduzido sem a regra
    oficial. Se o número da chave não bater com `nNFSe`, a tela avisa.
  - Fica em `chave_acesso` (decisão da 0077): a busca, a unicidade por empresa e a tela já
    funcionam; a CHECK aceita 44 dígitos para qualquer tipo e as 50 posições só para `NFSE`. A busca
    pela chave não diferencia maiúsculas.
- **CNPJ alfanumérico** (IN RFB 2.229/2024, emitido desde julho de 2026). O CNPJ do emitente pode
  ter letras nas 12 primeiras posições (os 2 DVs são números), e os DVs usam o valor ASCII − 48 de
  cada caractere (`cnpj_valido`; o exemplo oficial `12.ABC.345/01DE-35` está nos testes). A chave de
  44 posições da NF-e/NFC-e de um emitente assim também tem letras, nas posições 7 a 18 (NT
  2025.001), com o DV módulo 11 calculado do mesmo jeito (`chave_acesso_valida`). Para CNPJ e chave
  só de números, a conta é a de sempre. Tela e backend guardam sem pontuação e em maiúsculas e
  conferem os DVs do CNPJ e do CPF; no XML, CNPJ/CPF com DV errado fica vazio, com aviso. A 0077
  alarga as CHECKs de `emitente_documento` e `chave_acesso` da 0076 para isso, sem recusar nenhuma
  linha existente. A lista mostra `12.ABC.345/01DE-35`, e a busca pelo CNPJ ou pela chave não
  diferencia maiúsculas.
- Seguro: `<!DOCTYPE>` é recusado (sem DTD não há XXE nem "billion laughs"), só as cinco entidades
  do XML e referências numéricas, limite de 10 MB e de profundidade.
- Falha na leitura ou XML que não é nota vira **aviso** na tela; o operador preenche à mão.

## Passos de produção da 0077 (nada disto foi feito pelo PR)

1. Aplicar a `0077` pelo workflow **Aplicar migrations SQLx na produção**
   (`production-sqlx-migrations.yml`). Alarga as CHECKs do tipo (NFC-e), da chave (NFS-e de 50
   posições e CNPJ alfanumérico) e do CNPJ/CPF (alfanumérico), e acrescenta `campos_do_xml` (padrão
   `{}`); nenhuma linha existente muda.
2. A Edge Function `notas-fiscais` **não** precisa ser publicada de novo.
3. Instalar a versão do app com esta mudança. Antes do passo 1, o app novo falha ao listar notas
   (coluna `campos_do_xml` ausente): aplique a migration antes de distribuir o app.
4. Smoke test com um perfil Financeiro: anexar só o PDF de uma nota; "Acrescentar XML" e conferir os
   avisos; editar um campo; "Trocar XML" e conferir que o editado ficou; anexar o XML de uma NFC-e e
   ver "NFC-e" na lista; conferir `NOTA_FISCAL_EDITADA`, `NOTA_FISCAL_ARQUIVO_ACRESCENTADO` e
   `NOTA_FISCAL_ARQUIVO_TROCADO` na auditoria. Com um perfil que só tem Consultar despesas: o ⋯ não
   tem Editar, Acrescentar nem Trocar.

## Passos de produção da 0076 (nada disto foi feito pelo PR #324)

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
  `dEmi`, NF-e real de dez/2026 anonimizada (layout da reforma, com assinatura), NFS-e real do
  Padrão Nacional (Salvador) anonimizada, chave da NFS-e, CNPJ alfanumérico (DVs, chave e XML), NFC-e 4.00 fictícia, modelo por `ide/mod` ou pela chave, NFS-e, XML inválido, não-NF-e,
  chave com DV errado, XXE/DOCTYPE, tamanho), permissões por perfil-modelo e por comando
  (`exigir_gerencia`), validação (tipo × modelo da chave), mescla do XML, armazenamento em memória e
  "falha do provedor não grava linha" (anexar e acrescentar arquivo). Com
  `AUTOOS_NOTAS_TEST_DATABASE_URL` (banco descartável com as migrations), também a nota completa,
  acrescentar e trocar o XML mantendo o editado, editar com conflito de versão, chave de outra nota,
  empresa alheia e as funções de tíquete. Fixtures em `src-tauri/tests/fixtures/notas_fiscais/`.
- `src/public-status/notas-fiscais-function.test.ts`: a Edge Function.
- `src/lib/notas-fiscais.test.ts` e `src/pages/NotasFiscais.test.tsx`: regras da tela, lista,
  anexar com XML, aviso de XML não reconhecido, falha do armazenamento, apagar com PIN e
  confirmação, aba da OS.
- `src-tauri/src/commands/notas_fiscais_pdf_tests.rs`: DANFE e DANFSe reais anonimizados (texto em
  `tests/fixtures/notas_fiscais/danfe_nfe_texto.txt` e `danfse_texto.txt`) dão o mesmo que o XML da
  mesma nota; PDF gerado no teste lido de ponta a ponta; cupom NFC-e; CNPJ alfanumérico na chave;
  sem chave, rótulo faltando, PDF escaneado, malformado ou cortado (sem pânico); permissão.
- `src/pages/NotasFiscaisPdf.test.tsx`: anexar só com PDF preenche e envia; com XML junto só o XML
  é lido; XML depois do PDF substitui o que veio do PDF menos o editado; tirar o XML volta ao PDF;
  PDF escaneado e avisos.
- `src/pages/NotasFiscaisEdicao.test.tsx`: NFC-e na lista, acrescentar XML com PIN e avisos, trocar
  XML, arquivo de outro tipo recusado, falha do armazenamento, PIN negado, editar (pré-preenchido,
  campos do XML, versão enviada), conflito com outro computador, tipo × chave, CNPJ alfanumérico
  (DV errado na tela, envio normalizado, lista formatada) e permissões.
