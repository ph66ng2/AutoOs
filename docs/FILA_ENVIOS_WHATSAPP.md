# Fila de envios de WhatsApp

Todo WhatsApp enviado ao cliente por evento do atendimento passa por **um comando**, `solicitar_envio_whatsapp(equipamento_id, tipo, reenvio_manual, confirmar_incerto)`. A tela não monta nem transmite o texto: o backend busca os dados atualizados, congela o orçamento quando necessário, escolhe a mensagem, impede duplicidade e registra cada tentativa.

> **Estado atual:** fila, idempotência, gatilhos migrados e **processador central** implementados. O único transporte é a **Cloud API oficial da Meta**, sempre pela fila central: o desktop nunca envia WhatsApp sozinho. A integração com a Evolution API (envio direto do computador, "modo local") foi removida em 15/12/2026 por decisão do Paulo; a migration `0071` faz o processador atender também linhas antigas com `modo = 'LOCAL'` (ver "Configuração da empresa"). O webhook da Cloud API (`whatsapp-webhook`, migration `0069`) registra entrega e respostas do cliente; ver "Webhook da Cloud API". `codigo_verificacao` não existe.

## Tipos de evento

| Tipo | Quando | Identidade do evento | Origem na interface |
|---|---|---|---|
| `orcamento_informativo` | Ao concluir a verificação (automático) e botão de reenvio | `v:<orcamento_versoes.id>` | `useStatusEquipamento`, botão WhatsApp de orçamento |
| `equipamento_pronto` | Ao mudar para `PRONTO` (automático) e botão de reenvio | `s:<status_alterado_em em µs>` | `useStatusEquipamento`, botão WhatsApp de pronto |
| `os_aberta` | Ao criar a OS (`criar_equipamento`: Nova entrada e Balcão), só com `CLOUD_API` configurada | `o:<equipamento_id>` | Backend, depois do INSERT da OS (sem botão na tela) |
| `codigo_verificacao` | Etapa futura | — | — |

O orçamento só é enviado em `AGUARDANDO_APROVACAO`; o aviso de pronto só em `PRONTO` e exige a data confiável da mudança de etapa; o aviso de OS aberta só em `RECEBIDO` ou `EM_VERIFICACAO` (a OS ainda não passou da análise técnica). O tipo `orcamento_decisao` (link individual de decisão) foi removido na 0037: o banco recusa novos pedidos e o processador marca como `FALHOU`, sem enviar, qualquer pedido antigo que tenha sobrado.

O link de acompanhamento (`#/c/<token>`) **continua fora da fila**: o token só existe na tela que o gerou e o AutoOS guarda apenas o hash. O email também segue no fluxo atual.

## Garantias

- **Um pedido por evento.** `UNIQUE (empresa_id, equipamento_id, tipo, chave_evento)`. Repetir o gatilho automático devolve `JA_SOLICITADO` sem enviar.
- **Uma tentativa em andamento por pedido.** Bloqueio da linha do pedido e conferência da última tentativa (`PENDENTE`/`PREPARANDO`): dois cliques ou dois computadores no mesmo banco não enfileiram o mesmo evento duas vezes (o segundo recebe `EM_ANDAMENTO`).
- **Reenvio é gesto explícito.** `reenvio_manual = true` cria a tentativa seguinte do mesmo pedido, sempre rastreável.
- **Orçamento editado = novo evento.** O orçamento é congelado por `obter_ou_criar_versao`: se a versão aberta tem exatamente o mesmo conteúdo ela é **reaproveitada** (reenvio não invalida link nem pedido); se mudou, a versão antiga é encerrada, seus links caem e o novo conteúdo gera outro pedido.
- **Texto da versão congelada.** O informativo usa o `snapshot` da versão, não o que estiver na tela.
- **Histórico imutável.** Pedidos não mudam; tentativas só saem de `PREPARANDO` uma vez. Nada é apagado (exceto por exclusão do equipamento).

## Estados de uma tentativa

| Estado | Significado | Pode repetir? |
|---|---|---|
| `PENDENTE` | Na fila central, ainda não reservada | Não (`EM_ANDAMENTO`). Após 6 horas sem ser enviada vira `FALHOU` (nunca saiu) |
| `PREPARANDO` | Reservada pelo processador; chamada à Cloud API em curso | Não (`EM_ANDAMENTO`). Após 2 minutos vira `INCERTA` |
| `ENVIADA` | Provedor **aceitou** o pedido (não prova entrega) | Só por reenvio manual |
| `FALHOU` | Nada saiu ou o provedor recusou (sem telefone, sem configuração, falha de conexão, HTTP 4xx) | Reenvio manual, sem confirmação |
| `INCERTA` | Pode ter saído: tempo esgotado, HTTP 5xx, instância interrompida | **Somente** com `confirmar_incerto` |

Resultados do comando: `ENFILEIRADA`, `FALHOU` (sem telefone, empresa sem Cloud API, senha retida, recusa do cliente), `EM_ANDAMENTO`, `JA_SOLICITADO` e `REQUER_CONFIRMACAO`. `ENVIADA` e `INCERTA` são estados que o processador grava depois; o comando do desktop não os devolve mais. A interface pede confirmação ao operador em `REQUER_CONFIRMACAO` e, no card de decisão, quando o orçamento já foi enviado.

## Dados e privacidade

- `envios_whatsapp_pedidos` e `envios_whatsapp_tentativas` (migration `0033`), com RLS por empresa e sem acesso de `anon`, `authenticated` ou `service_role`.
- O telefone fica **mascarado** na tentativa (`5571****8888`); o número completo continua só em `comunicacoes`, como antes.
- O token e a URL de decisão não entram em log, em `erro_resumo` (sanitizado, até 300 caracteres) nem no histórico: `comunicacoes` recebe um texto sem o link. O teste de integração confere isso.
- A tabela `comunicacoes` continua sendo o histórico visível por equipamento; é gravada **depois** do resultado, uma linha por tentativa. Se a gravação falhar, a fila mantém o registro.
- Permissões: sessão desbloqueada (`require_sensitive_access`). Não há configuração de WhatsApp no desktop: identificadores ficam em `envio_whatsapp_config_empresa` e o token só nos segredos do processador.

## Processador central (vários computadores no mesmo banco)

Quem envia é sempre a Edge Function `envio-whatsapp`, pela Cloud API. O desktop valida o evento, congela o orçamento, monta o conteúdo e grava a tentativa como `PENDENTE` (`ENFILEIRADA` para a tela). Ele não chama o provedor e não tem o token do provedor.

### Configuração da empresa

`envio_whatsapp_config_empresa` guarda só identificadores (`provedor = 'CLOUD_API'`, `cloud_phone_number_id`, `cloud_waba_id`, `cloud_idioma`); o token fica nos segredos da função.

- **Sem linha, ou com o provedor antigo (`EVOLUTION`):** a empresa não tem quem envie. `solicitar_envio_whatsapp` grava a tentativa já como `FALHOU` ("O WhatsApp da empresa não está configurado (API oficial da Meta).") e a tela segue para o **Enviar manualmente**. O aviso de OS aberta não é criado.
- **`modo` não decide mais nada.** Desde a `0071`, `obter_config_envio_whatsapp` devolve a linha com `CLOUD_API` e `cloud_phone_number_id` numérico seja qual for o `modo`, e o desktop olha só o provedor. Uma linha antiga `modo = 'LOCAL'`, `provedor = 'CLOUD_API'` (o caso da BMI em produção) já funciona como central; trocar para `CENTRAL` é só arrumação. As colunas `modo` e `evolution_api_url` continuam na tabela (nada foi apagado), mas o código não as lê; os padrões de linha nova passaram a `CENTRAL`/`CLOUD_API`.

A função `envio-whatsapp` (separada de `portal-cliente`) faz, a cada execução do Cron:

1. `varrer_envios_whatsapp`: reserva parada há mais de 2 minutos vira `INCERTA`; fila parada há mais de 6 horas vira `FALHOU`. Ambos geram linha no histórico.
2. Repete `reservar_envios_whatsapp(instância, 1)` (`FOR UPDATE SKIP LOCKED`): instâncias simultâneas recebem tentativas diferentes, e nada fica reservado esperando a vez. Limite de 25 por execução e 100 s.
3. Para cada uma: confere que o evento ainda vale (orçamento não editado; equipamento ainda `PRONTO`; OS aberta ainda em `RECEBIDO`/`EM_VERIFICACAO`, regra da 0070), busca a configuração da empresa, envia e conclui com `concluir_envio_whatsapp`.
4. A conclusão tem trava de posse: se a reserva foi varrida, uma resposta tardia não sobrescreve o resultado. Se a própria conclusão falhar na rede (3 tentativas), a tentativa fica para a varredura marcar como `INCERTA`; **a mensagem nunca é reenviada**.

Classificação do resultado: 2xx = `ENVIADA`; 4xx e falha de conexão (DNS, recusa) = `FALHOU`; 5xx, tempo esgotado e qualquer outra falha de rede = `INCERTA`. Mensagens de erro são limpas de tokens, URLs e sequências hexadecimais antes de gravar, e a função não registra token, link nem telefone em log (teste cobre isso).

### Transporte

- **Cloud API (único):** `POST https://graph.facebook.com/<versão>/<phone_number_id>/messages` com `type: template`, nome do modelo gravado no payload pelo desktop (`os_aberta_v3`, `orcamento_pronto_v3`, `equipamento_pronto_v3`; o nome do modelo não é o tipo do evento) e parâmetros de corpo na ordem de `parametros`. O botão "Acompanhar no site" é URL fixa do modelo; a função não envia componente de botão. Parâmetros vazios viram `-` (a Meta recusa vazio). O texto dos modelos submetidos precisa casar com os parâmetros enviados. Uma configuração que não seja Cloud API falha sem chamar ninguém.

### Segredos e configuração

Segredos da função (nunca no banco nem no desktop):

| Segredo | Conteúdo |
|---|---|
| `ENVIO_WHATSAPP_PROCESSOR_SECRET` | 32+ caracteres; o Cron o envia no cabeçalho `x-processador-secret` |
| `WHATSAPP_TOKENS` | JSON `{"<empresa_id>": "<token do provedor>"}` |
| `WHATSAPP_GRAPH_VERSION` | Opcional (padrão `v21.0`) |

Agendamento (execute uma vez no projeto, guardando o segredo no Vault do Supabase):

```sql
select cron.schedule('envio-whatsapp', '10 seconds', $$
  select net.http_post(
    url := 'https://<projeto>.supabase.co/functions/v1/envio-whatsapp',
    headers := jsonb_build_object(
      'Content-Type', 'application/json',
      'x-processador-secret', (select decrypted_secret from vault.decrypted_secrets where name = 'envio_whatsapp_processor_secret')
    ),
    body := '{}'::jsonb,
    timeout_milliseconds := 110000
  );
$$);
```

Ativar uma empresa:

```sql
insert into envio_whatsapp_config_empresa (empresa_id, modo, provedor, cloud_phone_number_id, cloud_waba_id)
values (<id>, 'CENTRAL', 'CLOUD_API', '<phone_number_id>', '<waba_id>')
on conflict (empresa_id) do update set modo = 'CENTRAL', provedor = 'CLOUD_API',
  cloud_phone_number_id = excluded.cloud_phone_number_id, cloud_waba_id = excluded.cloud_waba_id,
  atualizado_em = now();
```

Para parar os envios de uma empresa, apague a linha ou o token dela em `WHATSAPP_TOKENS`: as tentativas passam a falhar com motivo claro e a tela oferece o envio manual. O que já está `PENDENTE` expira em 6 horas se não for enviado.

Antes de ligar uma empresa: aplicar as migrations até a 0071, publicar a função, definir os segredos, agendar o Cron e testar com um número interno.

## Conteúdo da mensagem

`MensagemWhatsapp` (backend) carrega o modelo (`template`), os `parametros` e o texto equivalente para o histórico (`historico`). Tudo é gravado em `mensagem_payload` junto com destinatário, telefone e tipo de comunicação; o processador envia o modelo e grava o `historico` em `comunicacoes` ao concluir.

## Destinatário e senha do portal

- **Destinatário escolhido no pedido.** `solicitar_envio_whatsapp` resolve o destinatário pelo cadastro atual, na ordem descrita em `PORTAL_CLIENTE.md` ("Envio do orçamento"). A fila grava o nome e o telefone desse momento; o processador central não refaz a escolha.
- **`senha_portal` não é persistida.** A senha criada no envio chega ao comando só nessa chamada. Não entra em `envios_whatsapp_pedidos`, em `envios_whatsapp_tentativas`, em `erro_resumo`, em log nem em `comunicacoes`, onde fica mascarada (`••••-••••-••••`).
- **Senha nova nunca vai pelo WhatsApp automático.** Com senha nova do portal (contato com acesso e portal ligado), o comando **não enfileira**: não grava pedido nem tentativa e volta `estado: FALHOU`, `senhaRetida: true` e a mensagem "O envio pelo WhatsApp não leva a senha do portal. Use o envio manual.". A tela abre **Enviar manualmente** com a senha. Sem senha nova (o contato já tem senha), enfileira normalmente, com os modelos abaixo.

Como a senha nova nunca entra na fila, nenhum payload gravado carrega a senha nem a máscara.

## Modelos de template (Cloud API)

| Caso | Modelo | Parâmetros |
|---|---|---|
| OS aberta | `os_aberta_v3` | 3: contato, equipamento, OS (`#123`) |
| Orçamento sem senha nova (sem portal, só acompanha ou pode decidir) | `orcamento_pronto_v3` | 4: contato, equipamento, total, prazo |
| Equipamento pronto | `equipamento_pronto_v3` | 3: contato, equipamento, valor |

`orcamento_portal_v2` e `orcamento_portal_acompanhar_v2` (com senha nova) não são mais montados pelo código: só existiam para o envio direto do computador, e a fila nunca leva a senha. `orcamento_informativo`, `orcamento_portal` e `equipamento_pronto` (modelos) deixaram de ser usados pelo código, mas continuam aprovados na Meta: uma tentativa `PENDENTE` criada antes do deploy leva o nome antigo no `mensagem_payload` e sai normalmente. Plano de transição e quando apagá-los em `MODELOS_WHATSAPP_META.md`.

## Aviso de OS aberta (`os_aberta`, migration 0070)

- **Gatilho:** `criar_equipamento`, depois que a OS já foi gravada. Cobre a Nova entrada (`Equipamentos.tsx`) e a entrada rápida do Balcão (`Balcao.tsx`), os dois únicos caminhos de criação de OS na interface. Não há importação nem "duplicar OS" que crie OS; seeds e testes que fazem `INSERT` direto não disparam.
- **Best effort:** qualquer falha (sem sessão, erro de banco) vira só um aviso no log. A criação da OS nunca falha nem é desfeita por causa do WhatsApp.
- **Só com a Cloud API configurada** (`envio_whatsapp_config_empresa.provedor = 'CLOUD_API'`; o `modo` não importa, uma linha `LOCAL` legada também vale). Sem essa configuração **nada é enviado automaticamente**; `solicitar_envio_whatsapp` com `os_aberta` devolve `FALHOU` sem gravar pedido nem tentativa.
- **Sem aviso e sem erro na tela** quando o cliente tem `receber_whatsapp = false`, quando não há telefone válido (responsável da OS, senão o do cliente), quando a OS não está em `RECEBIDO`/`EM_VERIFICACAO` ou quando a empresa não tem a Cloud API configurada. Nada é gravado nesses casos. Os avisos de orçamento e de equipamento pronto seguem a mesma regra de `receber_whatsapp`: com a recusa explícita, `solicitar_envio_whatsapp` devolve `FALHOU` sem gravar pedido, versão ou tentativa (vale também para o pedido direto e o reenvio manual do `os_aberta`). O processador também reconfere `receber_whatsapp` ao reservar: se o cliente recusar depois de o pedido entrar na fila, a tentativa fica inválida e não é enviada.
- **Idempotência:** chave `o:<equipamento_id>` (CHECK da 0070 só aceita `o:` para `os_aberta`), sem `versao_id`. Repetir o gatilho devolve `EM_ANDAMENTO`/`JA_SOLICITADO`; reenvio manual segue o padrão (nova tentativa do mesmo pedido). Não há botão de reenvio na tela.
- **Histórico:** `comunicacoes.tipo = 'OS_ABERTA'` ("Aviso de OS aberta" no resumo da OS).
- **Resposta do cliente:** se o cliente citar esta mensagem, o webhook liga a resposta a esta OS pelo `wamid`, como nos outros avisos.

> **Aprovação da Meta:** `os_aberta_v3`, `orcamento_pronto_v3` e `equipamento_pronto_v3` precisam estar aprovados antes do deploy que liga os envios. Nomes, ordem e quantidade de parâmetros são o contrato de `MODELOS_WHATSAPP_META.md`.

## Orçamento de venda (`orcamento_venda`, migration 0072)

O orçamento de venda de insumos (`orcamentos_insumos`, tela **Vendas de insumos**) é enviado pela mesma fila e pelo mesmo processador. O pedido não tem OS: `envios_whatsapp_pedidos.equipamento_id` é nulo e `orcamento_insumos_id` aponta o orçamento (FK composta com `empresa_id`); um CHECK exige exatamente um alvo conforme o tipo. Cada pedido tem a chave `i:<uuid>`: todo envio da tela é um pedido novo e rastreável.

- **Pedido:** `solicitar_whatsapp_venda` (mesma permissão de enviar o orçamento de venda, FINANCIAL_ACTIONS, com PIN; auditado como `INSUMOS_QUOTE_WHATSAPP_QUEUED`) chama a função SQL de mesmo nome, que trava o orçamento, confere a versão (`atualizado_em`), o opt-in, o telefone e a Cloud API, e grava a tentativa `PENDENTE` com o **texto personalizado congelado**, o telefone, o `phone_number_id` e o status anterior. Um segundo pedido só entra se a tela viu a última tentativa (`tentativa_vista`) e ela não está em andamento; depois de `INCERTA`, só com confirmação explícita.
- **Na hora de enviar** o processador chama `preparar_whatsapp_venda`, que reconfere versão, opt-in (`receber_whatsapp` precisa ser `true`), telefone, Cloud API e a janela, e grava o caminho escolhido (`caminho_venda` = `LIVRE` ou `MODELO`, `motivo_modelo_venda` = `JANELA_FECHADA` ou `META_131047`).
  - **Janela aberta** (o cliente mandou mensagem ao número da empresa há menos de **23 h 30 min**, margem de 30 min sobre as 24 h da Meta): mensagem livre (`type: "text"`) com o texto exatamente como escrito (até 4096 caracteres).
  - **Janela fechada:** modelo `mensagem_orcamento_v3` (ver `MODELOS_WHATSAPP_META.md`) com nome, `OI-<n>` e o texto normalizado; `texto_resumido_venda` registra se o texto foi cortado.
  - **Recusa por janela (131047):** se vier na resposta da chamada, o processador prepara de novo (`p_janela_recusada`) e manda o modelo na mesma tentativa, uma vez. Se vier depois, pelo status `failed` do webhook (o mais comum na Cloud API), o gatilho `trg_whatsapp_venda_recusa_janela` devolve o orçamento ao status anterior ao envio (só se nada mudou desde a marcação) e enfileira **uma** nova tentativa com o modelo forçado, auditada como `INSUMOS_QUOTE_WHATSAPP_TEMPLATE_FALLBACK`. Quando o `failed` chega antes de o processador gravar o `wamid` (fica em `whatsapp_status_pendentes` e é aplicado na conclusão, antes da marcação `ENVIADO`), `autoos_registrar_historico_envio` faz a mesma queda logo depois de marcar, na mesma transação: o orçamento nunca fica `ENVIADO` com a mensagem recusada. As duas entradas usam `autoos_whatsapp_venda_cair_para_modelo`, que só cai uma vez por pedido.
  - Log do processador: só `envio_whatsapp_venda_caminho <tentativa> <caminho> <motivo>`; nunca telefone nem texto. Erros da Meta na venda guardam só o HTTP e o código numérico (o corpo do erro pode ecoar o texto do cliente).
- **Status do orçamento:** vira `ENVIADO` (com `enviado_em` e auditoria `INSUMOS_QUOTE_SENT`) **só quando a tentativa conclui `ENVIADA`** e o orçamento ainda está na versão congelada. `PENDENTE`/`PREPARANDO`: a tela mostra "Envio na fila" e o status não muda. `FALHOU`: status não muda, a tela mostra o motivo e oferece reenviar ou "Abrir no WhatsApp". `INCERTA`: status não muda; reenviar exige confirmar que a primeira pode ter saído. Resposta 200 da Meta sem `wamid` conta como `INCERTA`. Uma falha de entrega informada depois pelo webhook (exceto o 131047 acima) aparece na tela, mas não desfaz o `ENVIADO`.
- **Fallback manual:** "Abrir no WhatsApp" (wa.me com a mesma mensagem; marca `ENVIADO` ao abrir, como antes) aparece com o motivo quando o envio automático não é possível (cliente sem opt-in, sem telefone válido, empresa sem Cloud API, orçamento já decidido) ou quando o envio falhou/ficou incerto.
- **Janela de 24 h:** `whatsapp_ultima_entrada (empresa_id, phone_number_id, telefone, ultima_mensagem_em)` guarda só o instante da última mensagem recebida por número comercial e telefone (chave de `autoos_whatsapp_chave_telefone`, sem o 9º dígito). Nada de texto, nome ou `wamid`. O webhook atualiza a linha para **toda** mensagem recebida, inclusive as que não ligam a uma OS e reações removidas; mensagens de sistema da Meta não contam. Vale o `timestamp` assinado do evento; reentrega e evento fora de ordem nunca adiantam nem prorrogam a janela, e evento com mais de 24 h é ignorado. Trocar o número comercial da empresa invalida a janela antiga.
- **Resposta do cliente** que cita o orçamento de venda gera o alerta "Resposta no WhatsApp: orçamento OI-<n>" no sino (não cai no cruzamento com OS).
- **Ao vivo:** `envios_whatsapp_tentativas`, `envios_whatsapp_entregas` (com `ref` = orçamento) e `whatsapp_ultima_entrada` avisam `autoos_mudancas`; a tela de envio relê o status (`obter_whatsapp_venda`, leitura de fundo) e reabre a previsão quando a janela vence.

## Testes

- Unitários Rust (`cargo test --bin autoos envio_whatsapp`): formatação, mensagens, modelos contra a documentação, senha retida, mascaramento, payload sem texto livre.
- Integração (`npm run qa:integrations:whatsapp-queue`, em banco `autoos_stock_test*`; o processador é simulado pelas funções SQL, nada é enviado): empresa sem Cloud API (falha registrada), linha `LOCAL` legada atendida pelo processador, idempotência, reenvio, concorrência (uma só tentativa), resultado incerto → confirmação, recusa definitiva, cliente sem telefone, tentativa abandonada, imutabilidade, versão do orçamento (reenvio reaproveita a versão; edição gera novo evento), tipo `orcamento_decisao` recusado.
- Frontend: serviço de WhatsApp, processador (`envio-whatsapp-function.test.ts`) e webhook (`whatsapp-webhook-function.test.ts`).
- Orçamento de venda: na integração da fila, pedido sem OS, permissão, repetição recusada, modelo com janela fechada, falha que não marca enviado, janela aberta pelo webhook (sem texto guardado), mensagem livre, 131047 síncrono e assíncrono (uma vez só, inclusive com o status chegando antes do `wamid`), margem de 23 h 30 min, evento antigo, opt-in reconferido, versão antiga e CHECK de alvo; no processador, livre × modelo, parâmetro normalizado e cortado, 131047, modelo não aprovado, 200 sem `wamid` e logs sem telefone nem texto.

- Banco: concorrência de reservas (20 tentativas, 4 processadores), posse na conclusão, varredura, imutabilidade e permissões como `service_role` (sem acesso direto às tabelas).
- Integração Rust (fila): enfileirar sem chamar o provedor, fila que impede duplicidade, 8+ reservas simultâneas sem repetição, histórico e fila sem senha, orçamento editado antes da reserva.
- Edge Function (`envio-whatsapp-function.test.ts`): autenticação do Cron, reserva uma a uma, Cloud API, configuração ausente ou com provedor antigo (falha sem chamar ninguém), classificação de erros, evento obsoleto, token ausente, conclusão repetida, e ausência de segredos em log.

## Webhook da Cloud API (`whatsapp-webhook`)

Edge Function separada do processador. Recebe os eventos do número configurado em `envio_whatsapp_config_empresa` (`provedor = CLOUD_API`, `cloud_phone_number_id`). Ela **não responde ao cliente, não registra aprovação ou recusa e não mexe em senha**: só registra entrega, liga a resposta à OS e avisa a equipe.

- **GET (verificação da Meta):** com `hub.mode=subscribe` e `hub.verify_token` igual a `WHATSAPP_WEBHOOK_VERIFY_TOKEN` (comparação em tempo constante), devolve `hub.challenge` em texto puro (200). Qualquer outra coisa, ou token não configurado (mínimo 16 caracteres), devolve 403.
- **POST (eventos):** o corpo **bruto** é conferido com `X-Hub-Signature-256` (`sha256=<hex>`, HMAC-SHA256 com `WHATSAPP_APP_SECRET`) antes de ser lido como JSON. Assinatura ausente ou diferente = 401; segredo não configurado = 503 sem processar nada. Evento válido, mesmo irrelevante, recebe 200 com `{"ok":true}`, sem detalhes. Se a gravação no banco falhar, a função devolve 503 para a Meta reenviar; o que já foi gravado é deduplicado.
- **Roteamento:** pelo `value.metadata.phone_number_id`. Número que não está em nenhuma empresa é ignorado sem gravar nada. O `modo` da linha não importa.

Cada evento é uma chamada a uma função SQL (`SECURITY DEFINER`, só `service_role` executa) que deduplica e aplica o efeito na mesma transação.

### Entrega (`statuses[]`) → `envios_whatsapp_entregas`

A tentativa continua imutável depois de concluída; a entrega fica numa tabela à parte, uma linha por tentativa, achada pelo `mensagem_externa_id` (o `wamid` que a Cloud API devolve no envio e que o processador já grava).

| Status da Meta | Estado | Regra |
|---|---|---|
| `sent` | `ENVIADA` | |
| `delivered` | `ENTREGUE` | |
| `read` | `LIDA` | |
| `failed` | `FALHOU` | Só antes da entrega; grava `erro_codigo` (só dígitos) e `erro_resumo` limpo (sem URL nem número, até 300 caracteres). É final. |

O estado nunca regride (um gatilho recusa `LIDA` → `ENTREGUE`, sair de `FALHOU` ou apagar). Evento fora de ordem (`read` antes de `delivered`) ainda grava o momento que faltava. **Status antes do `wamid` (`PENDENTE`):** o provedor responde ao envio antes de `concluir_envio_whatsapp` gravar o `wamid`, então `sent`/`delivered`/`read`/`failed` podem chegar antes de existir tentativa com aquele id. Nesse caso o webhook não descarta: guarda o status em `whatsapp_status_pendentes` (uma linha por `wamid` e status; repetição não muda nada; só código de erro e resumo limpo, sem telefone nem texto) e responde 200. Quando `concluir_envio_whatsapp` grava o `wamid`, um gatilho aplica os pendentes na ordem `sent`, `delivered`, `read`, `failed`, pelo mesmo caminho do webhook (mesma deduplicação e mesma regra de não regredir), e os apaga; só vale se o número do status pertence à empresa da tentativa. Uma trava por `wamid` impede que o status e a gravação se cruzem sem se enxergar. Falha ao aplicar nunca desfaz a conclusão do envio. Pendentes que nunca casam (mensagem de outra origem) são apagados depois de 7 dias. `SEM_ENVIO` agora só ocorre quando o `wamid` já pertence a um envio que não é deste número ou empresa, ou quando duas tentativas o reivindicam: nesse caso nada é gravado.

### Respostas do cliente (`messages[]`)

A resposta é ligada à OS, nesta ordem:

1. **Mensagem citada:** `context.id` (ou a mensagem da reação) é o `wamid` de um envio central → a OS desse envio.
2. **Telefone:** sem citação, liga só se houver **exatamente uma** OS em `AGUARDANDO_APROVACAO`, entre as empresas do número, com esse telefone (destino do envio central, telefone da OS ou contato ativo do cliente). A comparação usa DDI 55 e ignora o nono dígito, porque o `from` da Meta pode vir sem ele.
3. **Duas ou mais candidatas:** não liga a nenhuma (`AMBIGUA`).

Com OS: uma linha em `comunicacoes` (`tipo = RESPOSTA_CLIENTE`, `canal = WHATSAPP`, texto completo até 4000 caracteres; a OS mostra "De:" e "Recebida") e um alerta `WHATSAPP_RECEBIDO` no sino, com o trecho da mensagem. O gatilho de `comunicacoes` (0065) atualiza a OS aberta nos outros computadores. Sem OS e com uma só empresa no número, o sino recebe o alerta "Mensagem no WhatsApp sem OS identificada", com o telefone, para a equipe localizar o cliente. Com o número compartilhado por várias empresas e sem OS, nada é gravado. Botões, respostas de lista, reações e legendas viram texto (`Reagiu com 👍`, `[Imagem] legenda`); mídia não é baixada.

### Deduplicação

`whatsapp_webhook_eventos` guarda a chave de cada evento com efeito: `m:<wamid>` para mensagem e `s:<wamid>:<status>` para status, com `UNIQUE (chave)`. A reentrega da Meta cai no `ON CONFLICT DO NOTHING` e não repete comunicação nem alerta.

### Tabelas e permissões (0069)

`whatsapp_webhook_eventos` e `envios_whatsapp_entregas` têm `empresa_id`, FK composta, RLS por empresa e nenhum acesso de `anon`, `authenticated` ou `service_role` às tabelas. `whatsapp_status_pendentes` não tem `empresa_id` (o status chega antes de se saber a qual envio pertence): RLS ligado sem política e nenhum acesso direto, só as funções (dono) a tocam. `service_role` só executa `whatsapp_webhook_registrar_status` e `whatsapp_webhook_registrar_mensagem`. A 0069 também acrescenta `WHATSAPP_RECEBIDO` aos tipos de `portal_alertas`.

### Privacidade

Nenhum segredo, telefone, nome do perfil ou texto do cliente vai para log ou resposta. O log só tem o código da falha (`HTTP_500`, `REDE`). O evento guarda o telefone mascarado.

### Segredos da função

| Segredo | Conteúdo |
|---|---|
| `WHATSAPP_APP_SECRET` | App secret do app da Meta (Configurações do app › Básico). Sem ele, o POST devolve 503. |
| `WHATSAPP_WEBHOOK_VERIFY_TOKEN` | Texto aleatório de 16+ caracteres, o mesmo digitado na configuração do webhook na Meta. |

A função usa também `SUPABASE_URL` e a chave de servidor (`SUPABASE_SECRET_KEYS` ou `SUPABASE_SERVICE_ROLE_KEY`), que o Supabase fornece. `verify_jwt = false` em `supabase/config.toml`: a Meta não envia JWT, e a autenticação é a assinatura.

### Ativar

1. Aplicar a migration `0069`.
2. Publicar a função pelo `deploy-edge-functions.yml`, digitando `whatsapp-webhook` (fica fora de `todas`, como a `envio-whatsapp`).
3. Definir os dois segredos.
4. No app da Meta (WhatsApp › Configuração): URL de retorno `https://<projeto>.supabase.co/functions/v1/whatsapp-webhook`, o mesmo token de verificação, e assinar o campo **messages** da WABA.
5. Conferir que `envio_whatsapp_config_empresa.cloud_phone_number_id` é o Phone number ID do número.

### Testes

- `whatsapp-webhook-function.test.ts`: verificação GET, assinatura (válida, inválida, ausente, segredo ausente), parâmetros enviados ao banco, 503 em falha, nada além das duas entradas, logs sem dados.
- `npm run qa:integrations:whatsapp-queue` (passo 14): aviso de OS aberta criado por `criar_equipamento` (um pedido, modelo e parâmetros, repetição sem duplicar, validade na reserva, histórico `OS_ABERTA`, nada gravado sem opt-in/telefone ou sem Cloud API, linha `LOCAL` legada e linha `CENTRAL` com o mesmo resultado, OS criada mesmo com falha ao enfileirar).
- `npm run qa:integrations:whatsapp-queue` (passo 13): entrega sem regredir, `FALHOU` final, dedupe, ligação por citação e por telefone (sem o nono dígito), ambíguo sem OS, número desconhecido sem gravação, OS continua aguardando sem resposta de orçamento.

## Próximos passos

1. Testar com a Meta e ajustar os modelos aprovados aos parâmetros.
2. Mostrar a entrega (`envios_whatsapp_entregas`) na OS e avisar a equipe quando um orçamento falhar na entrega. Reconciliar as tentativas `INCERTA` exige o `wamid`, que a tentativa incerta normalmente não tem.
3. Menu de resposta ao cliente (PR3).
4. `codigo_verificacao` (modelo de autenticação) pelo mesmo processador.

## Decisão: só a API oficial da Meta (15/12/2026)

- **Evolution removida.** Ela imita o WhatsApp Web, vai contra os termos do WhatsApp e o banimento é permanente; em produção todas as tentativas por ela falharam. O código de envio direto do computador (Evolution, chaveiro `autoos`/`whatsapp_config`, comandos `salvar_config_whatsapp`, `carregar_config_whatsapp`, `enviar_whatsapp` e `solicitar_aviso_pronto_grupo`) e o cartão de WhatsApp em Configurações › Integrações saíram. Uma entrada antiga no chaveiro dos computadores fica sem uso.
- **O que mandava WhatsApp direto e agora não manda:** o link de acompanhamento (copiar o link), o orçamento de venda (abre o `wa.me` com o texto pronto) e "Avisos por cliente" (copiar o texto ou abrir o `wa.me`).
- **Senha nova do portal** nunca vai pelo WhatsApp automático: o técnico usa **Enviar manualmente**.
- **Na Meta:** `orcamento_pronto_v3`, `equipamento_pronto_v3` e `os_aberta_v3` foram submetidos (aguardando aprovação; `MODELOS_WHATSAPP_META.md`).
- **Enquanto a empresa não tem a Cloud API configurada:** o orçamento sai por e-mail e o diálogo **Enviar manualmente** (copia e cola, ou abrir o WhatsApp do suporte com o texto pronto) abre ao finalizar a verificação sempre que o WhatsApp não foi enfileirado.
