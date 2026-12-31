# Portal das Impressoras do Cliente

Evolução de `status.bmitag.com.br`: o cliente entra com CPF/CNPJ + a senha que a equipe criou para o contato, vê todos os atendimentos do cadastro e responde ao orçamento publicado. Funciona com o AutoOS desktop fechado: login, resposta e efetivação rodam no Supabase.

> **Estado (18/10/2026): infraestrutura na produção, portal desligado em todas as empresas.** Migrations 0030–0038 aplicadas pelo workflow de produção; Edge Function `portal-cliente` publicada; Cron `portal-efetivar-respostas` agendado (pg_cron). Falta: segredo `PORTAL_CLIENTE_SECRET`, subir a página nova em `status.bmitag.com.br` e ligar o piloto (ver Ativação e Roteiro de teste). Migrations do portal: `0035_portal_cliente.sql`, `0036_portal_senha.sql` (senha criada pelo operador), `0038_portal_por_empresa_so_senha.sql` (chaves por empresa, login por código removido) e `0039_portal_dados_ampliados.sql` (cliente, valores, etapas, fotos, histórico, ordem de compra e contato de retorno; ainda não aplicada na produção).

Usa as versões e respostas de orçamento das migrations 0031–0032 (`docs/ACEITE_ORCAMENTO_ONLINE.md`) e a configuração de WhatsApp central (`docs/FILA_ENVIOS_WHATSAPP.md`, 0034). É o **único** caminho de resposta online: o link individual `#/o/<token>` foi removido na 0037.

## Jornada

0. **Senha criada pelo operador (padrão, migration 0036).** Nos detalhes do equipamento (**Dar acesso a um contato**) ou em Clientes → Contatos e Portal, o operador libera o portal para o contato e cria a senha (o AutoOS sugere uma senha forte; ele pode digitar outra com 8+ caracteres, letras e números). Os dados de acesso aparecem para entregar ao contato. O login confere só o hash bcrypt (`pgcrypto`); desde a 0064, a senha definida pela equipe também fica guardada em `portal_senhas_visiveis` para a equipe consultar depois (ver "Senha visível para a equipe"). O cliente entra com **CPF/CNPJ + senha**. A senha é **por contato**, não por CNPJ: é ela que diz quem entrou, se pode decidir e a quem a resposta é atribuída (senhas repetidas no mesmo CPF/CNPJ são recusadas). A senha vale por tempo indeterminado: para trocar ou se esquecer, o contato fala com a equipe, que cria outra. Trocar a senha desconecta o contato; retirar o acesso apaga a senha. Antes de aceitar/recusar, se a última conferência tiver mais de 10 minutos, o portal pede a senha de novo. Limite: 8 tentativas por CPF/CNPJ a cada 15 minutos.
   O CNPJ pode ser alfanumérico (0082): a tela, a Edge Function e o banco aceitam com ou sem máscara e em minúsculas (`00.000.000/E08G-12` = `00000000e08g12`). Aplique a 0082 **antes** de publicar a Edge Function `portal-cliente` e o site do portal.
1. **Sem login por código.** A entrada por código enviado por WhatsApp/email existiu na 0035 e foi removida na 0038: só há senha. O CPF/CNPJ sozinho nunca dá acesso, e senha errada e CPF/CNPJ inexistente têm a mesma resposta.
2. **Lista.** Todos os atendimentos com `empresa_id` + `cliente_id` do cadastro, separados em **Atuais** e **Histórico** (entregues e encerrados). Ordenação por atividade recente (padrão) ou data de entrada. O cartão mostra equipamento, série, patrimônio, entrada e etapa colorida. O selo “Aguarda sua resposta” saiu do cartão; o resumo do topo continua contando os orçamentos que aguardam resposta. Ver “Orçamento em preparação” abaixo.
3. **Detalhe.** A tela pública de status (`StatusView`: logo, etapa com pulso, linha do tempo, data) + orçamento publicado (versão, itens, total, validade) + pedidos enviados + cartão de contato.
4. **Responder.** Aceitar ou recusar o **orçamento inteiro** (sem aprovação parcial). Recusar passa antes por "Tem certeza que quer recusar?", que só oferece o contato da equipe ("Qualquer dúvida, entre em contato conosco") e "Recusar mesmo assim". Aceitar/recusar exige confirmação com impressora e valor e uma verificação feita há menos de 10 minutos (senão o portal pede a senha de novo). O comprovante tem protocolo `R-<id>`.
5. **WhatsApp opcional.** Depois de registrar, o portal oferece a mensagem pronta (`wa.me`) e “Copiar mensagem”. O registro e o alerta já existem; fechar o WhatsApp não perde nada.
6. **Mudei de ideia.** Por 10 minutos (`orcamento_aceite_config.janela_correcao_minutos`, mínimo 10 desde a 0043; era 15) quem respondeu pode trocar ou cancelar. A equipe vê “resposta recebida, em prazo de correção” e o desktop recusa aplicar nesse período.
7. **Efetivação.** Terminado o prazo, `portal_efetivar_respostas_vencidas` aplica APROVADO/REPROVADO numa transação com as regras de `aprovar_orcamento`. Se não conseguir, a resposta fica pendente, a equipe recebe alerta e o cliente vê “precisa ser confirmada pela equipe” — nunca uma aprovação falsa. Depois de efetivada, o botão vira **Solicitar correção** (pedido ao operador; não desfaz peças nem trabalho).
8. **Sem negociação no portal.** Decisão do produto: o portal não oferece nem sugere negociação (sem botão, texto ou mensagem pronta). Quem quiser conversar usa o contato geral da equipe. Os pedidos antigos `orcamento_solicitacoes.tipo = NEGOCIAR` continuam no banco e no histórico, mas a função do portal recusa pedido novo desse tipo. Se a equipe mudar valores, altera o orçamento e clica em **Publicar no Portal do Cliente**: nasce uma nova versão e a anterior deixa de aceitar respostas.

## Fluxo de trabalho da equipe

**Uma vez (ativação):** aplicar as migrations, publicar `portal-cliente`, agendar a efetivação e ligar `portal_enabled` + `online_enabled` (ver Ativação). Em Configurações → Portal do Cliente, preencher o cartão “Fale com a equipe”.

**Uma vez por contato do cliente (direto do equipamento):** o quadro do orçamento mostra “Quem responde no portal”. Nos detalhes do equipamento, a aba do portal tem o bloco **Acesso ao portal**: o login (CPF/CNPJ do cliente, com **Copiar**), os contatos com nível (“Aprovar e recusar” ou “Só acompanhar”) e se têm senha (“Senha criada” ou “Sem senha”). Cada contato com senha tem **Ver senha** (PIN com a mesma permissão de criar a senha, auditado como `PORTAL_PASSWORD_VIEWED`), com **Copiar senha** e **Copiar login e senha**; **Gerenciar em Contatos** abre a janela já na tela de contatos. Sem ninguém, **Dar acesso a um contato** abre uma janela: escolher o contato (o responsável vem marcado), “pode responder orçamentos”, **Liberar acesso e criar senha**. Falta o contato? **Cadastrar ou editar contatos** abre os contatos na mesma janela e volta com o novo já marcado. A senha sai com **Enviar por WhatsApp** (link `wa.me` aberto no navegador; não passa pelo servidor nem fica no histórico) ou **Copiar**. O mesmo continua em Clientes → Contatos e Portal.

**WhatsApp do orçamento:** se o destinatário (responsável ou cliente) é um contato que responde pelo portal, a mensagem automática diz para aceitar/recusar em status.bmitag.com.br; para os outros continua “responda APROVADO”. Na Cloud API, sem senha nova, todo destinatário recebe o modelo `orcamento_pronto_v3` (detalhes pelo site; responder a mensagem para a equipe registrar a decisão; quem tem acesso ao portal também decide por lá); a senha nova nunca vai pelo WhatsApp automático (o pedido volta `senhaRetida` e o técnico usa o envio manual).

**Em cada atendimento:**

1. Recepção e verificação seguem como hoje. O cliente acompanha as etapas no portal.
2. **Finalizar Verificação** → `AGUARDANDO_APROVACAO` e o WhatsApp informativo automático. O envio congela a versão do orçamento, e versão aberta = orçamento visível no portal. Se o WhatsApp não saiu ou o orçamento mudou, use **Publicar no Portal do Cliente** nos detalhes do equipamento.
3. O cliente entra, confere e **aceita** ou **recusa**.
4. No AutoOS: aviso azul “Aceite recebido — confirma às HH:MM”, o equipamento sobe na lista e o quadro do orçamento fica âmbar. **Não comece o serviço antes do horário**: o cliente ainda pode desfazer.
5. Passados 10 minutos, o servidor efetiva sozinho (status, pagamento “a combinar” se vazio, baixa de estoque) e chega o aviso verde “Orçamento aprovado pelo cliente”. Daí em diante o fluxo é o de sempre (manutenção → pronto → entrega), e o cliente vê as etapas no portal.

**Exceções:**

| Situação | Aviso | O que fazer |
|---|---|---|
| Cliente quer negociar (só pedidos antigos, de antes de sair do portal) | Violeta “Cliente quer negociar” + mensagem | Combinar com o cliente, alterar o orçamento e **Publicar** de novo (versão nova; a anterior para de aceitar resposta) |
| Efetivação falhou (etapa ou orçamento mudou, peça sem serviço…) | Vermelho “Aceite não efetivado” + motivo | Abrir o atendimento → **Revisar e aplicar decisão** |
| Cliente pediu correção depois de efetivado | Âmbar “Cliente pediu correção” | Conversar e, se for o caso, **Corrigir decisão do orçamento** (desfaz pagamento, serviços e baixas com escolha sobre o estoque) |
| Cliente respondeu por telefone/WhatsApp | — | **Aprovar/Reprovar** direto no equipamento, como antes |

## Envio do orçamento

Ao concluir a verificação (e no reenvio), o orçamento vai para **um** contato, o destinatário. Quem envia precisa da permissão financeira ou de "Elaborar e enviar orçamentos" (`PREPARE_QUOTES`). A regra está em `resolver_destinatario_orcamento` e `preparar_acesso_portal` (`src-tauri/src/commands/portal_cliente.rs`).

### Destinatário

Entre os contatos ativos da OS com celular válido, nesta ordem:

1. O responsável da OS.
2. Um contato que decide e já tem senha.
3. O primeiro contato por nome.

Sem contato com celular, o sistema pergunta **"Quem recebe o orçamento?"** e grava o contato escolhido no cadastro do cliente antes do envio. Cliente PJ novo exige um contato com celular. Cliente PF ganha um contato criado a partir do próprio cadastro. Não há constraint no banco: a regra fica no aplicativo.

No reenvio por e-mail do menu da OS, o sistema mostra o destinatário retornado pelo mesmo resolvedor e o consulta novamente após o PIN. Se o endereço estiver ausente ou se o destinatário mudar durante a confirmação, o e-mail não é enviado.

### Acesso ao portal antes do envio

Antes de cada envio, `preparar_acesso_portal` garante que o destinatário consiga entrar no portal:

| Situação do contato | O que o envio faz |
|---|---|
| Decide (`DECIDIR`) | Mantém. |
| Só acompanha (`ACOMPANHAR`) | Mantém. Nunca vira `DECIDIR`. |
| Sem acesso (`NENHUM`) | Passa a `ACOMPANHAR`. Nunca vira `DECIDIR`. |
| Sem senha | Cria a senha na hora (ver abaixo). |
| Com senha | Não troca a senha. A mensagem pede a que ele já tem. |

Com o portal desligado para a empresa, nada disso acontece: o envio sai sem a parte do portal.

A senha criada no envio é uma exceção consciente à regra "a senha de quem decide é criada por quem tem a permissão financeira". Ela só é criada quando ainda não existe, pelo fluxo de envio do orçamento, por quem tem a permissão financeira ou "Elaborar e enviar orçamentos". Esse fluxo não aceita senha digitada: a senha é sempre gerada pelo sistema.

Quem tem só "Acessos do portal" (`MANAGE_STATUS_LINKS`, ex.: Recepção) também passa por `preparar_acesso_portal` e cria a senha de quem só acompanha, mas **não** gera senha (nem nova senha) para um contato `DECIDIR`: o envio recusa com "Este contato decide orçamentos…". Se o contato `DECIDIR` já tem senha, nada é gerado e o preparo segue. A mesma regra vale para criar, trocar ou remover a senha manualmente (`definir_senha_portal_contato`, `SenhaPortalDialog.tsx`); ela está em `permissoes_senha_portal`.

### Senha gerada e mascaramento

- A senha é gerada pelo sistema, em três blocos separados por hífen. O login usa o hash (`portal_definir_senha_contato`); a cópia legível vai para `portal_senhas_visiveis` na mesma transação (0064). Se ela repetir a de outro contato do mesmo CPF/CNPJ, o sistema tenta outra, até 5 vezes.
- Ela aparece uma única vez, no diálogo de envio.
- Não vai para log. A auditoria (`PORTAL_ACCESS_PREPARED`) registra só que uma senha foi criada, nunca o valor.
- Não vai para comunicações: o histórico grava a senha mascarada, `••••-••••-••••`.

### Mensagens

- **Sem portal** (contato sem acesso, ou portal desligado): mensagem informativa, como antes; na Cloud API, modelo `orcamento_pronto_v3` (contato, equipamento, total e prazo).
- **Pode aceitar ou recusar**: aponta para o Portal das Impressoras com CPF/CNPJ e senha. Cloud API: `orcamento_pronto_v3` (4 parâmetros) quando o contato já tem senha.
- **Só acompanha**: aponta para o portal com CPF/CNPJ e senha, mantém "responda APROVADO". Cloud API: `orcamento_pronto_v3` quando o contato já tem senha.

As duas variantes com portal trazem também o nome do contato, a empresa e o CNPJ/CPF. Com senha nova, o envio não é enfileirado: volta `senhaRetida` e o técnico usa o envio manual (o WhatsApp automático sai só pela fila central com a Cloud API, que nunca leva a senha). O histórico do envio manual grava `Senha: ••••-••••-••••`.

No e-mail:

- O cliente recebe o mesmo conteúdo do WhatsApp, **sem cópia** e **com a senha visível**.
- A cópia interna (gerência e técnico) vai em e-mail separado, com assunto "[Cópia] ..." e a senha mascarada.
- Fica uma única comunicação gravada, com a senha mascarada.


### Envio manual e falha

Se o envio falha por qualquer motivo (WhatsApp ou e-mail), abre **Enviar manualmente**, com a senha. Dali o técnico envia pelo WhatsApp, pelo e-mail ou copia o texto. Fechar o diálogo sem usar nenhum desses botões avisa que a senha não aparece de novo.

### Nova senha

- Contato sem senha: o envio cria uma.
- Contato com senha: o envio não troca. A mensagem pede a senha que ele já tem.
- **Gerar nova senha** (no envio manual) só funciona se o contato ainda não entrou com a senha atual. Depois que entrou, a troca segue pela equipe, como na Jornada.

### Orçamentos pendentes de publicação

OS em `AGUARDANDO_APROVACAO` sem versão aberta no portal (casos antigos, de antes do envio publicar sozinho) aparecem em Configurações → Portal do Cliente, no card do Portal, como **Enviar orçamentos pendentes ao portal (N)**. O botão some com N = 0, pede PIN (`MANAGE_STATUS_LINKS` ou `PREPARE_QUOTES`) e publica uma OS por vez pelo mesmo caminho de "Publicar no Portal do Cliente" (um evento de versão por OS). Uma falha, como prazo vencido, não interrompe as outras: entra no resumo exibido no fim e no evento `BUDGET_PORTAL_BULK_PUBLISH`. O card do portal continua visível só para quem tem `MANAGE_STATUS_LINKS`.

### Prazo e prorrogação

- O prazo de aprovação fica em **Alterar orçamento**.
- Quando o prazo termina, a janela de prorrogação oferece **Prorrogar e publicar** (publica no portal) ou **Prorrogar e enviar** (também envia ao cliente). Só quem tem a permissão financeira ou "Elaborar e enviar orçamentos" pode prorrogar (`prorrogar_prazo_orcamento`), e só enquanto o orçamento aguarda aprovação.
- Se o cliente já respondeu, prorrogar anula a resposta pendente, depois de confirmação.
- O prazo vale até o fim do dia em Brasília.

## Retirada, Ordem de serviço e título do orçamento

- **Endereço de retirada (em PRONTO).** O bloco de endereço traz **Como chegar** (abre a rota no Google Maps), **Abrir no Google Maps** e **Compartilhar endereço**. Este último usa o compartilhamento do celular, com nome, endereço e link do mapa; sem essa função no navegador, copia o endereço. O mesmo bloco aparece no link individual `#/c/` quando o atendimento está em PRONTO (campo `retirada`, ver `docs/PORTAL_STATUS_PUBLICO.md`).
- **Ordem de serviço (PDF).** Em Documentos, baixa a mesma ficha oficial de recebimento emitida no sistema, sem serviços nem valores. Só aparece o botão quando o arquivo oficial foi publicado; sem ele, informa que o documento está disponível no balcão. Ver “PDFs oficiais no portal” abaixo.
- **Orçamento em preparação.** Em AGUARDANDO_APROVACAO sem orçamento publicado, o título do detalhe é “Orçamento em preparação” (tom indigo, na 3ª etapa da linha do tempo). Na lista, o mesmo título aparece quando o atendimento está aguardando aprovação sem resposta pendente. Limitação: a lista decide isso só no front, sem saber se há versão publicada. Se as respostas online estiverem desligadas, ou a versão estiver encerrada ou vencida sem resposta, a lista mostra “Orçamento em preparação” mesmo com orçamento. O detalhe mantém o título do servidor quando há orçamento.

## Estados

| Cliente vê | Operador vê | Significado |
|---|---|---|
| Proposta aberta, botões | — | Versão aberta, sem resposta |
| Resposta registrada, “até HH:MM você pode mudar de ideia” | Alerta + “resposta recebida, em prazo de correção”; aplicar bloqueado | Dentro do prazo |
| “Está sendo efetivada” | “aguardando efetivação automática” | Prazo terminou, processador ainda não rodou |
| “Orçamento aprovado/recusado”, efetivada em… | Alerta “efetivado”, status APROVADO/REPROVADO | Efetivada pelo sistema |
| “Precisa ser confirmada pela equipe” | Alerta vermelho + motivo + “Revisar e aplicar decisão” | Efetivação falhou (etapa mudou, orçamento alterado, atendimento transferido, peças sem serviço, produto inativo) |
| “A equipe está revisando esta proposta” | — | Versão encerrada por edição, sem nova publicação |
| “O prazo desta proposta terminou” | — | `valido_ate` vencido |
| “O portal está temporariamente indisponível” | — | Portal desligado para a empresa (`portal_config_empresa`) ou falha do servidor |
| Atendimento some da lista | — | `cliente_id` mudou (transferido) |

## Conflitos tratados

- **Cliques repetidos / duas abas / dois contatos.** `portal_registrar_resposta` trava equipamento e versão (mesma ordem do desktop) e confere a resposta vigente que o cliente viu. Clique repetido devolve o mesmo comprovante; tela velha recebe `RESPOSTA_DESATUALIZADA`; outro contato não muda a resposta de quem respondeu (`RESPOSTA_DE_OUTRO_CONTATO`). Teste real com 6 chamadas simultâneas: 1 resposta.
- **Proposta alterada com a página aberta.** A resposta leva `versaoId`; versão encerrada → `PROPOSTA_ALTERADA`; a página fecha a confirmação e mostra a versão nova. A atualização automática (60 s) também derruba a confirmação antiga.
- **Isolamento.** Lista e detalhe filtram por `empresa_id` e `cliente_id` da sessão, nunca por nome ou série (o contrato SQL cobre série repetida em outra empresa e `cliente_nome` sem vínculo).
- **Permissão por contato.** `cliente_contatos.portal_acesso`: `NENHUM`, `ACOMPANHAR` (vê status e orçamento) ou `DECIDIR` (também responde). Liberar `DECIDIR` exige a permissão financeira. Inativar ou mudar de cliente zera o acesso, apaga a senha e encerra as sessões; corrigir telefone/email não mexe no acesso (0038). Passar um contato a `DECIDIR` apaga a senha anterior: a senha de quem decide é criada por quem tem a permissão financeira.
- **Efetivação concorrente.** Quatro processadores simultâneos: uma efetivação, uma baixa de estoque, um alerta.

## Regras de efetivação (`portal_efetivar_resposta`)

Espelha `aprovar_orcamento` + `aplicar_decisoes` (`src-tauri/src/commands/equipamentos.rs`, `orcamento_estoque.rs`) para o orçamento inteiro:

- confere etapa `AGUARDANDO_APROVACAO`, versão aberta e igual à verificação, resposta ainda vigente, vínculo do contato com o cliente do atendimento e verificação da mesma empresa;
- valida serviços (ids únicos, valores e peças) e recusa peças antigas sem serviço vinculado;
- registra a decisão de cada serviço, baixa estoque limitado ao saldo (o resto vira pendência, estoque nunca negativo), grava `movimentacoes_estoque` com a mesma referência do desktop;
- preserva o orçamento original, grava `forma_pagamento_codigo = 'A_COMBINAR'` se estava vazia, muda status/datas/`atualizado_em` (a tela aberta do operador passa a dar conflito de concorrência, como deve);
- auditoria `BUDGET_APPROVED`/`BUDGET_REJECTED` atribuída a “Portal do cliente: <contato>” com `origem=PORTAL_CLIENTE`.

**Diferença deliberada:** o valor efetivado é o da versão que o cliente aceitou (`orcamento_versoes.valor_total`). O desktop, ao aprovar todos os serviços, usa `verificacoes.custo_total`; se os dois divergirem, o portal mantém o preço que o cliente viu.

Respostas antigas de origem `PORTAL` (link removido) ou `EQUIPE` só existem em bancos de teste e, se aparecerem, continuam com conferência manual.

## Banco (`0035`, `0036`, `0038`, `0039`)

| Objeto | Função |
|---|---|
| `cliente_contatos.portal_acesso` + trigger | Acesso por contato; inativar ou mudar de cliente zera o acesso |
| `portal_config_empresa` (0038) | Chaves por empresa: `portal_enabled` (login e consulta) e `respostas_enabled` (aceitar/recusar; exige o portal ligado). Sem linha = desligado |
| `portal_cliente_config` | Reverificação e duração da sessão (globais do produto). `portal_enabled` daqui não é mais lido |
| `portal_contato_empresa` | Cartão “Fale com a equipe” (Configurações → Portal do Cliente); `endereco` (até 300) e `maps_url` (só https, até 500) vieram na 0039 |
| `portal_codigos` | Histórico do login por código (removido na 0038) |
| `portal_sessoes` | Hash do token de sessão, `verificada_em`, expiração; só sessões `metodo = SENHA` valem |
| `orcamento_respostas` (+colunas) | `PORTAL_CLIENTE`, contato, sessão, efetivação automática e falha; `ordem_compra` (1 a 60 caracteres, 0039) |
| `orcamento_solicitacoes` (+colunas) | `NEGOCIAR` e contato; `contato_telefone` / `contato_email` de retorno (0039) |
| `clientes.exige_ordem_compra` (0039) | Cliente que exige ordem de compra para aprovar pelo portal (padrão `FALSE`). Liga-se no cadastro do cliente, em "Exige ordem de compra para aprovar orçamentos", para qualquer cliente (CNPJ ou CPF); a lista de clientes mostra um selo nos que exigem. Vale para todos os contatos do cliente; pede só o número, sem anexo |
| `portal_alertas` | Alertas persistentes; só `lido_em`/`lido_por` mudam |
| `equipamentos.ultima_atividade_cliente_em` | Ordenação por atividade sem mexer no token de concorrência |
| `portal_*` (SECURITY DEFINER) | Única porta da Edge Function (`service_role` só tem EXECUTE nelas) |

## Contrato de dados ampliado (0039)

Tudo aditivo: as chaves antigas não mudaram e os parâmetros novos das funções têm `DEFAULT`. Aplique a migration **antes** de publicar a Edge Function. Exemplo completo de `detalhe` em `supabase/tests/portal_cliente_contract.sql` (seção “Dados ampliados”).

**`detalhe`** (além do que já havia):

| Chave | Conteúdo |
|---|---|
| `cliente` | `{ nome, documento (só dígitos), exigeOrdemCompra }` |
| `defeitoRelatado` | Texto do equipamento |
| `valores` | `{ orcamento, final, atual }` (`atual` = final, senão orçamento; `null` sem valor) |
| `etapas` | `[{ status, em }]` só com data conhecida, em ordem cronológica. Datas: cadastro, verificações, 1ª versão publicada, `data_aprovacao/reprovacao/pronto/saida`; manutenção/peça só como etapa atual (`status_alterado_em`). Data anterior ao cadastro é descartada |
| `fotos` | `[{ id, categoria, url, largura, altura }]` (ENTRADA, VERIFICACAO, SAIDA; até 60). O banco devolve `caminho`; a Edge Function troca por `url` (https mantida, senão `SUPABASE_URL/storage/v1/object/public/<caminho>`) e descarta caminhos suspeitos |
| `historico` | Respostas e solicitações de **todas** as versões, mais recente primeiro (até 100): `{ tipo RESPOSTA/SOLICITACAO, subtipo, versao, valor, em, contato, protocolo, mensagem, situacao, ordemCompra }`. `situacao` da resposta: estado atual, `DESFEITA` ou `SUBSTITUIDA`; da solicitação: `TRATADA`/`AGUARDANDO` |
| `contatoEmpresa` | Ganha `endereco` e `mapsUrl` |
| `temTelefone`, `temEmail` | Do contato logado (ao lado de `contato`, que continua o nome) |
| `orcamento.resposta.ordemCompra` | Da resposta vigente |

**Lista:** cada atendimento ganha `valorAtual`.

**`responder`:** `ordemCompra` opcional (até 60). Aprovar para um cliente com `exige_ordem_compra` sem ela dá `ORDEM_COMPRA_OBRIGATORIA` (422). O comprovante traz `ordemCompra` e o alerta da equipe mostra o número.

**`solicitar`:** `telefone` (10 a 13 dígitos), `email` (até 200) e `salvarNoContato`. Inválidos dão `CONTATO_INVALIDO` (400). `salvarNoContato` só preenche campos vazios do cadastro do contato logado, nunca sobrescreve. O alerta da equipe mostra o telefone/e-mail informados.

## Ativação (ambiente de teste primeiro)

Na produção: passos 1–3 feitos em 18/10/2026 até a 0038, exceto o segredo `PORTAL_CLIENTE_SECRET`; a 0039 e a função que a usa ainda não foram aplicadas; passos 4–6 pendentes.

1. Aplicar 0031–0039 pelo processo de migrations (`docs/PRODUCTION_MIGRATIONS.md`) e conferir os advisors de segurança do Supabase. A 0039 vai antes da Edge Function nova.
2. Publicar a Edge Function `portal-cliente` (`verify_jwt = false`, já em `supabase/config.toml`) com os segredos. Sem `PORTAL_CLIENTE_SECRET` (ou com menos de 32 caracteres), toda chamada responde 503 “Serviço temporariamente indisponível”:

| Segredo | Uso |
|---|---|
| `PORTAL_CLIENTE_SECRET` | 32+ caracteres; HMAC do limite de tentativas por documento |
| `PUBLIC_STATUS_RATE_LIMIT_SECRET`, `PUBLIC_STATUS_ORIGIN` | Os mesmos do `public-status` |

O portal não envia nada por WhatsApp nem email: não precisa de token de provedor.

3. Agendar a efetivação (o portal também efetiva ao listar/abrir, mas sem o Cron uma resposta só vira status quando alguém abre o portal):

```sql
create extension if not exists pg_cron;
select cron.schedule('portal-efetivar-respostas', '* * * * *',
  $$ select public.portal_efetivar_respostas_vencidas(50) $$);
-- conferir: select status, start_time from cron.job_run_details order by start_time desc limit 5;
```

4. Publicar a página pelo workflow `deploy-portal-site.yml` (aprovação em `production-portal-site`), que envia `dist-public-status/` com o `.htaccess`. A URL da função pode ser trocada com `VITE_PORTAL_CLIENTE_API_URL`.

As Edge Functions são publicadas pelo workflow `deploy-edge-functions.yml`, após aprovação em `production-edge-functions`. Aplique primeiro as migrations necessárias pelo `production-sqlx-migrations.yml` e só então aprove o deploy das funções. No disparo manual, o input `funcoes` aceita nomes separados por vírgula (`portal-cliente`, `public-status`, `envio-whatsapp`, `whatsapp-webhook`); `todas` ou vazio publicam `portal-cliente` e `public-status`. Num push, o workflow também publica as duas, mesmo que só uma tenha mudado: um deploy pendente pode ser cancelado por um push seguinte, e republicar código igual não tem efeito. A `envio-whatsapp` (fila central, ainda não ativada em produção) e a `whatsapp-webhook` (webhook do mesmo número; segredos `WHATSAPP_APP_SECRET` e `WHATSAPP_WEBHOOK_VERIFY_TOKEN`, ver `FILA_ENVIOS_WHATSAPP.md`) ficam fora da seleção automática e de `todas`: só sobem quando o nome é digitado. O workflow usa o secret `SUPABASE_ACCESS_TOKEN` e não aplica migrations.
5. No AutoOS: Configurações → Portal do Cliente → cartão “Fale com a equipe”; nos detalhes do equipamento, dar acesso ao contato e **Publicar no Portal do Cliente**.
6. Ligar para um piloto em Configurações → Portal do Cliente → **Portal do Cliente: funcionamento**: “Portal ligado” e “Clientes podem responder orçamentos” (PIN; respostas exigem a permissão financeira; auditoria `PORTAL_CONFIG_CHANGED`). As chaves são de cada empresa (`portal_config_empresa`, 0038): ligar numa empresa não liga nas outras. Ligar/desligar exige **Comunicação externa** (`COMMUNICATION_SETTINGS`); alterar respostas também exige `FINANCIAL_ACTIONS`. Não exige Gerenciar perfis.

Pausar: desligar “Portal ligado” derruba login e sessões na hora; nada é apagado. Desligar só as respostas mantém o acompanhamento. O cartão avisa quando respostas vencidas não estão sendo aplicadas (agendamento do passo 3 parado).

## Roteiro de teste do piloto

Pré-requisitos: passos 1–4 da Ativação concluídos; build do AutoOS a partir do master (Windows Test Build ou `npm run tauri dev` com `DATABASE_URL` da produção). Use **um cliente e um equipamento de teste**: o banco é o real.

**Função (sem tela)**

1. `POST https://sgaqvxubopgwysnyocjs.supabase.co/functions/v1/portal-cliente` com `Origin: https://status.bmitag.com.br`, `Content-Type: application/json` e `{"acao":"entrarSenha","documento":"00000000000","senha":"x"}` → **400** `SENHA_INVALIDA`. Se vier **503**, falta o `PORTAL_CLIENTE_SECRET` ou o `PUBLIC_STATUS_RATE_LIMIT_SECRET`.
2. Mesma chamada com `Origin: https://exemplo.com` → **403** “Origem não permitida”.

**Desktop (AutoOS), com o portal ainda desligado**

3. No equipamento de teste em **Aguardando aprovação** com orçamento: **Portal do Cliente** → **Dar acesso** → escolher um contato → “pode responder orçamentos” → criar a senha (anotar; aparece uma vez).
4. Entrar no portal com o CPF/CNPJ + essa senha → “O portal está temporariamente indisponível” (`PORTAL_PAUSADO`). A pausa só é conferida depois de uma senha válida; com senha errada a resposta é `SENHA_INVALIDA`.
5. Configurações → Portal do Cliente → **Portal do Cliente: funcionamento**: ligar “Portal ligado” e “Clientes podem responder orçamentos” (pede PIN). Conferir na auditoria o evento `PORTAL_CONFIG_CHANGED`.
6. **Publicar no Portal do Cliente**. A faixa do orçamento passa a “Aguardando resposta do cliente”.

**Portal (status.bmitag.com.br, celular e computador)**

7. Entrar com o CPF/CNPJ do cliente + senha. A lista mostra o equipamento em “Atuais” como “aguarda sua resposta”.
8. Com a proposta ainda aberta: conferir que nenhuma tela fala em negociar e que "Recusar orçamento" mostra "Tem certeza que quer recusar?" só com o contato da equipe e "Recusar mesmo assim".
9. **Aceitar** → confirmar impressora e valor (e a OC, se o cliente exigir) → comprovante com protocolo. Se a entrada tiver mais de 10 minutos, pede a senha de novo antes.
10. Dentro do prazo de correção: **Desfazer resposta** → volta a “aguardando resposta” e o comprovante some sem recarregar. Aceitar de novo.
11. No AutoOS: o sino mostra “Aceite recebido — confirma às HH:MM” (aba Portal do Cliente); a faixa mostra a resposta em prazo de correção, sem botão de aplicar.
12. Passado o prazo, em até 1 minuto (Cron) o equipamento vira **Aprovado** e o sino mostra “Orçamento aprovado pelo cliente”: pagamento “a combinar” (se não houver outro), peças baixadas do estoque até o saldo (o que faltar vira pendência); a auditoria atribui ao contato. Repetir com **Recusar** num segundo equipamento (passa pelo “Tem certeza?”) → **Reprovado**.
13. Link individual antigo `status.bmitag.com.br/#/c/<token>` de outro equipamento continua abrindo a tela de status.

**Isolamento, bloqueio e desligamento**

14. Entrar com um contato só **ACOMPANHAR**: vê status e orçamento, mas responder dá “Seu contato pode acompanhar, mas não responder”.
15. Atendimento de outro cliente nunca aparece na lista; outra empresa com o portal desligado continua desligada.
16. Senha errada 8 vezes no mesmo CPF/CNPJ → **Muitas tentativas… Aguarde 15 minutos**. Fica por último porque bloqueia aquele CPF/CNPJ por 15 minutos.
17. Desligar “Portal ligado” com a sessão aberta → a próxima ação no portal cai para “temporariamente indisponível”. Ao terminar o teste, deixar desligado se o piloto não for começar.

## Notificações no AutoOS (sino no canto superior direito)

- Abas **Todos**, **Erros** e **Portal do Cliente**, cada uma com “Não lidas” e “Histórico”. Erros reúne os erros do app e os alertas do portal que pedem ação (efetivação falhou).
- Alerta novo do portal vira aviso; **Ver** marca como lido e abre o atendimento. Se outra janela de detalhes estiver aberta, troca na hora; se houver formulário em preenchimento (cadastro, verificação, status, pagamento…), avisa e abre ao fechar o formulário.
- Alerta novo também atualiza a lista de Equipamentos em segundo plano (ordem “Alterados recentemente” inclui a atividade do cliente) e recarrega a resposta do atendimento aberto.
- Erros do app ficam guardados neste computador (até 50). **Copiar relatório** leva código (`AUTOOS:DB:<SQLSTATE ou categoria>`, `AUTOOS:23505:<restrição>`, `AUTOOS:OP`), descrição técnica, referência do log, contexto, tela e versão. O texto bruto do banco continua só no log (`autoos.log`), na linha com a mesma `referencia=`.

## Testes

- Contrato SQL: `psql --set ON_ERROR_STOP=1 --file=supabase/tests/portal_cliente_contract.sql` (também no job `qa-real` do CI).
- Edge Function: `src/public-status/portal-cliente-function.test.ts`. Portal: `src/public-status/PortalApp.test.tsx`. Desktop: `PortalAlertas.test.tsx`, `DecisaoOrcamentoCard.test.tsx`.
- `test_budget_stock` (integração real do desktop) continua passando com as mudanças.

## Limitações conhecidas

- A sessão fica no `sessionStorage` da aba: abrir outra aba exige novo login.
- A equipe conhece a senha do contato (decisão de produto: a troca é feita pela equipe). A resposta prova que alguém com a senha daquele contato respondeu.
- A senha identifica o contato; por isso duas senhas iguais no mesmo CPF/CNPJ são recusadas.
- Documento repetido em duas empresas com o mesmo contato não entra (não há como escolher a empresa com segurança).

## PDFs oficiais no portal (0047, 10/11/2026)

A OS e o orçamento não são mais desenhados pelo navegador do portal. O `PdfService` emite o documento oficial e manda seus bytes ao comando `publicar_documento_portal`. A prévia não publica: a publicação acontece só ao salvar/imprimir ou enviar, com o artefato final (inclusive o prazo escolhido no diálogo); o arquivo local e o anexo do e-mail usam esse mesmo artefato. Imprimir sem baixar também publica, em todas as prévias de OS/orçamento (Balcão, Equipamentos e Documentos do equipamento), inclusive depois de mudar o prazo no diálogo: a impressão aguarda a publicação e imprime os bytes canônicos. Imprimir e baixar o mesmo artefato publica uma vez só. Verificação com `adjusted_at` nunca é publicada como orçamento original. A OS é a ficha de recebimento do sistema, sem serviços nem valores. O e-mail e Documentos usam o construtor de orçamento ajustado quando existe `adjusted_at`.

O envio do orçamento original por e-mail fica registrado como `BUDGET_EMAIL_SENT`, mesmo com o portal desligado. `BUDGET_PUBLISHED_TO_PORTAL` registra a publicação de uma versão com o portal ligado, inclusive no modo de consulta. Com o portal desligado, a versão ainda é congelada e gera `BUDGET_VERSION_FROZEN`. Se a cópia interna falhar, o operador recebe um aviso e a auditoria registra `EMAIL_SEND_FAILED`.

O comando reutiliza a configuração Supabase Storage existente no keyring (`autoos/storage_config`); URL e chave de serviço não vão para o portal. A empresa vem da sessão ativa, nunca de um caminho enviado pelo frontend. Os arquivos ficam em `portal-documentos/<empresa>/<atendimento>/<tipo>/<versaoId ou 0>/<sha256>.pdf`, bucket **privado**, limite 15 MiB e MIME `application/pdf`. A referência fica em `portal_documentos_oficiais`, com FK por empresa, RLS e sem acesso de `anon`/`authenticated`.

A primeira OS publicada e o orçamento original de cada versão são canônicos: reemissões usam os bytes já publicados, inclusive no arquivo local e e-mail. O ajustado tem referência separada (`ORCAMENTO_AJUSTADO`) e pode avançar com uma nova revisão do atendimento. V1, V2 e ajustado aparecem com rótulos próprios; o original não é substituído pelo ajustado. A versão e o token `atualizado_em` são capturados antes de desenhar; registro desatualizado ou de outra empresa é recusado. Isso não cria versão de orçamento só por abrir uma prévia: um orçamento ainda não publicado fica sem referência; o envio por e-mail tenta publicar a versão antes de gerar seu anexo.

A publicação individual, em lote, por WhatsApp e após alteração de serviços também emite o arquivo oficial. Falha nesse trabalho em segundo plano não desfaz a publicação da proposta. No salvamento e no envio, a publicação é aguardada para reutilizar o canônico; uma requisição ao Storage tem timeout de 12 segundos, e a falha é capturada. Emissão, salvamento e e-mail continuam com os bytes locais. Há log e nova tentativa no próximo salvamento, emissão ou publicação; não há fila persistente de uploads.

Ao baixar, a Edge Function chama `portal_documentos_atendimento`: revalida a sessão por senha, contato ativo, portal ligado, empresa e cliente do atendimento. Cada documento guarda o `cliente_id` do equipamento na emissão e só é listado para esse cliente: se o equipamento trocar de cliente, o novo não vê os PDFs do anterior e recebe emissões próprias. O navegador manda só atendimento e ID do documento, nunca caminho/bucket. A função assina o caminho autorizado por **60 segundos** e o navegador salva o arquivo recebido, sem jsPDF. A política restritiva do bucket bloqueia `anon`/`authenticated` mesmo se existir uma política permissiva genérica. Uma URL já assinada continua válida até expirar, mesmo após revogar a sessão.

**Legado e comprovante.** Sem arquivo, o portal mostra “documento disponível no balcão”, sem botão para PDF paralelo. Não há reconstrução nem importação automática dos PDFs antigos guardados nos PCs; uma nova emissão oficial pode disponibilizá-los. O comprovante de entrega continua sendo gerado no navegador e é rotulado **“Comprovante de entrega — gerado no portal”** no botão e no próprio PDF.

### Implantação pelo Paulo (não executada neste PR)

1. Ordem das migrations: a `master` já tem #184 (0048) e #185 (0049); a 0047 deste PR é anterior a elas na numeração, mas nova no banco. `feature` tem 0045/0046 com outros conteúdos (`portal_publicado_e_servicos_aprovados` e `portal_servicos_atuais_aprovados`); 0045–0047 estão em `scripts/sqlx-reserved-migrations.txt`. Não copiar migrations de `feature` para `master`.
2. `production_migrate.rs` exige 0027–0044 e 0047–0049, com contagem de 47 arquivos (0001–0044, 0047–0049). Como 0048/0049 podem já estar aplicadas quando a 0047 chegar, aplicar a 0047 fora de ordem é esperado (SQLx aplica versões ausentes). Revalidar `node scripts/check-sqlx-migrations.mjs` e `cargo test --bin production_migrate`.
3. Pelo fluxo aprovado de migrations, aplicar 0047 ao banco interno conectado ao portal. No Supabase ela cria/configura o bucket privado e a política de Storage; no PostgreSQL sem schema `storage`, só cria tabela/funções. Não executar `supabase db push` com as migrations SaaS. Confirmar bucket `portal-documentos` privado, MIME PDF e políticas; executar os contratos num ambiente descartável equivalente antes de promover.
4. Publicar a Edge Function `portal-cliente` depois da migration; depois o site via `deploy-portal-site.yml` e o desktop atualizado. Usar os workflows e aprovações existentes. Nenhuma chave nova é necessária: a Edge usa o segredo de serviço já configurado, e cada PC emissor precisa da configuração de Storage no keyring apontando para o mesmo projeto do banco.
5. Piloto: emitir e imprimir uma OS; publicar/enviar orçamento V1; comparar SHA-256 do anexo e do download; alterar/publicar V2 e emitir ajustado; verificar os rótulos e os arquivos anteriores. Testar contato de outro cliente, sessão revogada, portal pausado, URL expirada e falha de Storage (emissão/envio devem continuar). Para OS antigas, confirmar a mensagem de balcão.

### Limitações e manutenção

- A primeira emissão canônica não é reescrita ao mudar opções de apresentação (por exemplo, prazo de execução da prévia) na mesma versão original. Para mudar uma proposta já publicada, publicar nova versão; o ajustado fica separado.
- PDFs anteriores à ativação não podem ser recuperados byte a byte do banco: existiam apenas nos PCs. Não são apresentados como documentos históricos oficiais reconstruídos.
- Upload pode ter sucesso e o registro falhar por concorrência, ou duas emissões concorrentes subirem arquivos diferentes antes de a primeira registrar o canônico. Esses objetos privados sem referência podem exigir limpeza administrativa futura; não apagar por nome sem conferir as referências. O portal só assina arquivos referenciados.
- Não houve implantação nem validação contra Storage real neste PR. O contrato SQL foi executado em PostgreSQL local descartável, incluindo simulação do schema Storage e políticas permissivas; o HTTP da assinatura é testado com mocks.

Testes adicionais: `supabase/tests/portal_documentos_contract.sql` (incluído no CI), `portal-cliente-function.test.ts`, `portal-documento-download.test.ts`, `PortalDetalhe.test.tsx`, `pdf-service.test.ts` e `db-portal-documentos.test.ts`.

## Permissões da equipe (0049)

- **Acessos do portal** mantém a chave `MANAGE_STATUS_LINKS`: enviar links de acompanhamento, criar/redefinir senhas e acessos dos contatos, publicar orçamentos e editar o contato público da empresa. Não permite tirar o portal do ar. Para contatos com `DECIDIR`, continuam valendo as verificações financeiras adicionais.
- **Comunicação externa** (`COMMUNICATION_SETTINGS`) unifica configuração SMTP/WhatsApp e ligar/desligar o Portal do Cliente. Alterar respostas pelo portal ainda exige também `FINANCIAL_ACTIONS`. `PREPARE_QUOTES` continua suficiente para os fluxos de envio/publicação de orçamento já permitidos, sem dar acesso às configurações.
- A migration de dados `0049` substitui `CONFIG_SMTP`/`CONFIG_WHATSAPP` pela nova chave, mantendo as demais permissões e `MANAGE_STATUS_LINKS`. É idempotente. Os modelos Recepção, Técnico e Financeiro passam a incluir Acessos do portal; não recebem Comunicação externa. Administrador tem tudo.
- Clientes desktop 0.6.2 não reconhecem a chave nova em perfis operacionais. O build novo exige as chaves mapeadas. Coordenar com Paulo uma **janela de manutenção para distribuir o build e executar a 0049**, mantendo os PCs fechados até concluir ambos; não integrar/aplicar em frota mista. Nenhuma migration de produção é executada por este PR.

## Senha visível para a equipe (0064, decisão de 24/11/2026)

O responsável do produto decidiu que a equipe pode consultar a senha do portal de um contato para repassá-la sem trocá-la, aceitando o risco: quem lê `portal_senhas_visiveis` ou um backup do banco lê as senhas.

- **O que é guardado:** só senhas definidas pelo app (criar ou trocar em `definir_senha_portal_contato`, ou geradas no envio em `preparar_acesso_portal`), por `portal_guardar_senha_visivel`, na mesma transação do hash. A função confere a senha com o hash atual antes de gravar.
- **Quando aparece:** `portal_ler_senha_visivel` só devolve a senha se o hash guardado junto ainda é o hash atual e o contato está ativo. Senhas criadas antes da 0064 não têm cópia: a tela pede para criar uma nova.
- **Quando é apagada:** o gatilho `trg_portal_limpar_senha_visivel` (AFTER UPDATE em `cliente_contatos`) apaga a cópia assim que o hash deixa de ser o guardado ou o contato é desativado: senha trocada ou removida, acesso retirado (`NENHUM`), contato ou cliente desativado, troca de cliente ou empresa e promoção a `DECIDIR` (o gatilho da 0038 zera o hash nesses casos). Senha que não vale mais não fica no banco nem nos backups seguintes. Excluir o contato apaga a cópia pela FK.
- **Quem vê:** `ver_senha_portal_contato` pede as mesmas permissões de criar a senha (`permissoes_senha_portal`) e grava `PORTAL_PASSWORD_VIEWED` (sem a senha) na mesma transação da leitura: se a auditoria falhar, a senha não é devolvida.
- **Na tela:** a senha mostrada fica ligada ao perfil que a consultou e some ao trocar de perfil, bloquear a sessão, editar os contatos ou quando outro computador altera aquele contato (ao vivo, `cliente_contatos`).
- **Fora do portal:** RLS ligado sem política e acesso revogado de `anon`, `authenticated` e `service_role`. A edge function e a API do Supabase não leem a tabela.
- **Se o cliente passar a criar a própria senha pelo portal** (ideia de primeiro acesso pelo link), essa senha não deve entrar aqui: o cliente costuma repetir senha de outros serviços.

