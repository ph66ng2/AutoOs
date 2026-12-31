# Portaria digital (WhatsApp do suporte)

Bot de triagem no número do suporte, que fica em coexistência com o app WhatsApp Business: identifica quem escreve, pergunta o assunto e passa a conversa para a pessoa certa, com alerta no sino. Quando alguém da equipe responde pelo app ou pelo WhatsApp Web, o bot se cala.

Esta parte começou pelo banco (PR 1), seguida pelo webhook (PR 2) e pelo motor de envio (PR 3). Os artefatos de ativação na Meta (PR 5) estão descritos em "Ativação (PR 5)" abaixo; a tela no AutoOS (PR 4) vem à parte. O BMIBOT (envio central, 0033–0071) não muda. O número da portaria tem outro `phone_number_id`; triggers nas duas configurações recusam o mesmo número, serializando a validação por advisory lock.

## Tabelas

Todas têm `empresa_id`, exceto `portaria_cnpj_cache`, que guarda dado público da Receita. Todas têm RLS ligado, sem políticas e sem concessões. Só o dono (o papel das migrations, que também é o do app desktop) e as funções `SECURITY DEFINER` acessam.

| Tabela | Conteúdo |
| --- | --- |
| `portaria_config` | Uma linha por empresa: `phone_number_id` (único, numérico), `waba_id`, `flow_id`, `ativa` (padrão `false`), `modo_observacao` (padrão `true`), fuso (`America/Bahia`), `horario` (JSON), `feriados`, atraso da primeira resposta (20 s), expiração (24 h), lembrete (30 min) e retenção (12 meses) |
| `portaria_assuntos` | Menu e responsáveis. Criados pelo gatilho ao inserir a config |
| `portaria_concorrentes` | CNPJs marcados como concorrentes (só a equipe vê) |
| `portaria_contatos` | Quem já passou pela portaria: CNPJ, razão social, situação, contato, WhatsApp do contato, marcações |
| `portaria_sessoes` | Um atendimento. Protocolo `PT-AAMMDD-NNN` (por empresa e dia, no fuso da empresa) e no máximo uma sessão aberta por número |
| `portaria_eventos` | Deduplicação por `wamid` e momentos de cliente, equipe e bot. Não guarda nenhum conteúdo de mensagem |
| `portaria_acoes` | Fila do bot (`PENDENTE` → `ENVIANDO` → `ENVIADA`/`FALHOU`/`INCERTA`, ou `CANCELADA`) |
| `portaria_cnpj_cache` | Resultado da consulta de CNPJ (BrasilAPI/ReceitaWS), válido por 30 dias |
| `portaria_protocolos` | Contador diário do protocolo |

### Assuntos iniciais

| Ordem | Código | Rótulo | Responsáveis |
| --- | --- | --- | --- |
| 1 | ORCAMENTO | Orçamento | Aline |
| 2 | INSUMOS | Compra de insumos | Aline |
| 3 | COMERCIAL | Comercial e vendas | Aline |
| 4 | FINANCEIRO | Financeiro | Aline |
| 5 | TECNICO | Suporte técnico | Ivan, Isaías |
| 6 | PROJETOS | Projetos (descrição: "RFID e coletor de dados") | Medeiros |
| 7 | OUTRO | Outro assunto (triagem) | Aline |

### Assunto EQUIPAMENTOS e fim do cartão de contato (0079, 24/12/2026)

A migration `0079_portaria_menu_enxuto_sem_cartao` é genérica e não grava dados de nenhuma empresa: ela só passa a aceitar o código `EQUIPAMENTOS` em `chk_portaria_assuntos_codigo` e para de enfileirar o cartão de contato. O menu de cada empresa (rótulos, responsáveis, encaminhamento e assuntos ativos) é configurado pela própria empresa na tela Portaria > Assuntos.

A mesma migration troca `portaria_concluir_acao` para não enfileirar mais `CARTAO_CONTATO` quando a `PASSAGEM` é concluída. O encaminhamento fica só com a mensagem de protocolo e o link `wa.me`. O tipo `CARTAO_CONTATO` continua válido nas constraints para ações antigas, e a Edge Function `portaria-whatsapp` encerra sem enviar qualquer `CARTAO_CONTATO` que ainda esteja na fila. Atenção: a 0074, se for reaplicada manualmente, recria `portaria_concluir_acao` com o enfileiramento antigo; nesse caso, reaplique a 0079 (e a 0080) depois.

### CNPJ ou CPF obrigatório (0080, 26/12/2026)

A migration `0080_portaria_cpf_obrigatorio` é genérica e não grava dados de nenhuma empresa. `portaria_contatos.cnpj` passa a aceitar 11 dígitos (CPF) ou 14 (CNPJ). O Flow pede **CNPJ ou CPF** obrigatório e deixa de ter a opção "Não possuo CNPJ". No banco, `portaria_cpf_valido` confere os dígitos do CPF; CPF válido segue para confirmação sem `CONSULTAR_CNPJ`; CPF inválido leva a marcação `CPF_INVALIDO`. Payloads antigos com `sem_cnpj` ou documento vazio continuam no fallback anterior. Se a 0074 for reaplicada à mão, reaplique a 0080 e a 0082 depois.

### CNPJ alfanumérico (0082, 30/12/2026)

O CNPJ pode ter letras nas 12 primeiras posições (IN RFB 2.229/2024); os 2 dígitos verificadores são números. A `0082_cnpj_alfanumerico` abre os `CHECK` de `portaria_contatos`, `portaria_concorrentes` e `portaria_cnpj_cache`, ensina `portaria_cnpj_valido` e `portaria_formatar_cnpj` a lidar com letras e troca a leitura "só dígitos" por `autoos_documento_normalizado` (tira máscara e rótulo, letras em maiúsculas, nunca descarta letra). Documento com letra fora do formato de CNPJ (`529982247A25`) leva `CNPJ_INVALIDO` ou `CPF_INVALIDO` e não é gravado; texto sem nenhum número conta como não informado. As fontes públicas podem ainda não conhecer esses CNPJs: nesse caso 404 conta como `INDISPONIVEL`, não como `NAO_ENCONTRADO`, e o atendimento segue. Não grava dados de nenhuma empresa.

O `rotulo` é o título da linha na lista interativa do WhatsApp, que a Meta limita a 24 caracteres (há um `CHECK` para isso). Por esse limite, "Projetos (RFID e coletor de dados)" ficou dividido em `rotulo` "Projetos" e `descricao` "RFID e coletor de dados" (a linha de baixo, até 72 caracteres). A semeadura usa `ON CONFLICT DO NOTHING`, então rodar de novo não desfaz o que a empresa editou.

## Estados

`NOVA` → `AGUARDANDO_FORMULARIO` → `AGUARDANDO_CONFIRMACAO` → `AGUARDANDO_ASSUNTO` → `ENCAMINHADA`. A sessão também pode ir para `EM_ATENDIMENTO_HUMANO` e é fechada como `ENCERRADA` (pela tela) ou `EXPIRADA`.

- `NOVA`: a sessão foi registrada, mas o bot ainda não falou. É onde ficam as sessões em modo observação. Se a portaria for ligada, a próxima mensagem do cliente dispara a primeira resposta.
- Cliente reconhecido pelo número vai para o menu (`MENU_ASSUNTO`). O número é procurado em `clientes.telefone`, `clientes.telefone_secundario` e nos contatos ativos de `cliente_contatos`, sempre na mesma empresa e com a chave `autoos_whatsapp_chave_telefone`, que ignora o nono dígito. Também conta quem já preencheu a portaria antes. Se o número bater com mais de um cliente, a sessão leva a marcação `CONFERIR_CADASTRO`.
- Quando a Meta fornece apenas `wa_user_id`, o contato salvo usa `u:<id>` e também é reconhecido nas sessões seguintes; as buscas do cadastro AutoOS continuam restritas às chaves numéricas de telefone.
- Desconhecido recebe `SAUDACAO_FLOW` mais um `LEMBRETE` agendado (atraso + `lembrete_apos_min`). As duas ações esperam o atraso da primeira resposta.
- Flow recebido:
  - CNPJ válido (14 posições, com ou sem letras): usa o cache, se existir, e senão enfileira `CONSULTAR_CNPJ` para o motor. Depois vem `CONFIRMAR_EMPRESA`.
  - CPF válido (11 dígitos): persiste o CPF, não consulta a Receita e vai direto para `CONFIRMAR_EMPRESA` (a mensagem mostra o CPF, sem razão social).
  - Documento vazio (payload antigo, sem `sem_cnpj`): o Flow é reenviado uma vez e, na segunda resposta, a sessão segue com `CNPJ_NAO_INFORMADO`.
  - CNPJ inválido, CPF inválido ou "sem CNPJ" (Flow antigo): vai direto para a confirmação, só com nome e WhatsApp (e o documento quando o CPF ou CNPJ foi gravado).
- Botões, com ids definidos pelo motor:
  - `confirmo` leva ao menu.
  - `corrigir` reenvia o Flow, no máximo 2 vezes. Depois disso, encaminha como OUTRO com a marcação `LIMITE_DE_CORRECOES`.
  - `assunto:<codigo>` leva à passagem.
- Texto livre:
  - Esperando o formulário: um lembrete, depois silêncio.
  - Na confirmação ou no menu: repete os botões ou o menu uma vez. Na segunda vez, encaminha como OUTRO para a Aline, com a marcação `ASSUNTO_NAO_ESCOLHIDO`.
- Passagem: grava o assunto e os responsáveis, calcula o horário no banco (`portaria_situacao_horario`: `DENTRO`, `ALMOCO` ou `FORA`), enfileira `PASSAGEM` e cria o alerta `PORTARIA_ENCAMINHADA` no sino. O título do alerta é `Portaria: {assunto} → {responsáveis} · {protocolo}`. O detalhe traz empresa, CNPJ, contato, telefones mascarados, se o cliente foi reconhecido, o horário e as marcações.
- Em `ENCAMINHADA`, o bot só registra as mensagens. Se o cliente escrever fora do horário e a passagem não tiver levado o aviso, sai um único `AVISO_FORA_HORARIO`.

Marcações: `CNPJ_INVALIDO`, `CPF_INVALIDO`, `CNPJ_NAO_ENCONTRADO`, `CNPJ_INATIVO`, `CONCORRENTE`, `SEM_CNPJ`, `CNPJ_NAO_INFORMADO`, `CONSULTA_INDISPONIVEL`, `NUMERO_DIFERENTE_DO_CADASTRO`, `FORMULARIO_ABANDONADO`, `CONFERIR_CADASTRO`, `ASSUNTO_NAO_ESCOLHIDO` e `LIMITE_DE_CORRECOES`. O cliente nunca vê nenhuma delas.

## Silêncio do bot

1. Eco da equipe (`portaria_registrar_eco`, vindo de `smb_message_echoes`, inclusive `edit` e `revoke`): a sessão vai para `EM_ATENDIMENTO_HUMANO`, grava o estado anterior ao eco, `humano_assumiu_em` (o primeiro eco) e `ultimo_humano_em`, e todas as ações `PENDENTE` são canceladas. Um `wamid` que o próprio bot enviou é ignorado. Se o eco chegar antes de `portaria_concluir_acao`, a conclusão sempre reconcilia o mesmo `wamid` como BOT. Com envios simultâneos, a sessão só restaura o estágio quando todas as ações de mensagem `ENVIANDO` forem concluídas; ecos humanos genuínos restantes mantêm o silêncio. Só restaura sessão que ficou humana por eco provisório (com estado anterior gravado); uma sessão que nasceu humana (eco anterior à sessão) nunca é restaurada por uma conclusão e mantém estado e marcas. Reabre as ações canceladas por qualquer eco da sessão já reclassificado como BOT, desde que valham no estado restaurado, preservando o horário agendado; não recria lembrete após resposta do cliente nem se já enviado ou pendente. As marcas humanas são recalculadas dos ecos `EQUIPE_APP` restantes.
   Durante essa corrida, enquanto existir uma ação `ENVIANDO`, entradas do cliente (Flow, botão/lista, texto ou outra mensagem) ficam temporariamente em `portaria_entradas_pendentes_eco`, ordenadas pelo recebimento no banco e pelo `wamid`. Para Flow, o buffer mantém somente o hash SHA-256 do token, nunca o token em claro. Se a conclusão reclassificar o eco como BOT, os argumentos são removidos da tabela e as RPCs originais são executadas novamente após a restauração do estado; a função interna compara o hash guardado diretamente com os hashes da sessão, enquanto a RPC pública continua aceitando somente o token original. Se houver eco humano real, as entradas temporárias são apagadas sem resposta do bot. O buffer só é apagado (eco humano real, falha/incerteza do envio) quando nenhuma outra ação de mensagem da sessão continua `ENVIANDO`; também é apagado no encerramento, na expiração e no abandono de uma ação `ENVIANDO`. Conteúdo de mensagens da equipe nunca é armazenado.
2. A reserva (`portaria_reservar_acoes`) confere de novo antes de cada envio e cancela a ação nestes casos:
   - a sessão está em atendimento humano, encerrada ou expirada;
   - chegou eco depois de a ação ser criada;
   - o estado da sessão não combina mais com a ação;
   - a portaria foi desligada ou posta em observação;
   - a ação está atrasada há mais de 30 min.
3. Um eco que chega antes da mensagem do cliente fica em `portaria_eventos`. Na mensagem seguinte, se houver eco para o número nas últimas 24 h, depois do último encerramento, a sessão já nasce em `EM_ATENDIMENTO_HUMANO` e nada entra na fila.
4. Com `ativa = false` ou `modo_observacao = true`, o banco registra e classifica as mensagens, mas não enfileira nada.
5. Ação `ENVIANDO` abandonada (padrão: 2 min) vira `INCERTA` e nunca é repetida sozinha.
6. O bot volta a atender um número só depois que a sessão dele é fechada. Isso acontece de dois jeitos:
   - pela tela, com "Encerrar atendimento" (`portaria_encerrar_sessao`);
   - por expiração: `sessao_expira_horas` sem mensagem do cliente e sem eco. A expiração acontece em `portaria_expirar_sessoes()` e também na entrada seguinte, sem esperar a varredura.

O formulário é marcado como abandonado (`FORMULARIO_ABANDONADO`, com o alerta `PORTARIA_ABANDONADA`, uma vez só) quando a sessão fica em `AGUARDANDO_FORMULARIO` sem mensagem do cliente por atraso + 2 × `lembrete_apos_min`. Também é marcado na expiração, se ainda não tiver sido.

`account_update` com `ACCOUNT_OFFBOARDED` → `portaria_marcar_offboarded(waba_id ou phone_number_id, motivo)`: desliga a portaria, cancela a fila e cria o alerta `PORTARIA_DESCONECTADA`.

## Funções

| Quem chama | Funções |
| --- | --- |
| Webhook (service_role) | `portaria_empresa_do_numero`, `portaria_registrar_entrada` (compatibilidade), `portaria_registrar_entrada_texto` (entrada com texto, persiste só a resposta à pergunta), `portaria_registrar_eco`, `portaria_registrar_resposta_flow(phone_number_id, wamid, de, wa_user_id, flow_token, resposta, momento)`, `portaria_registrar_botao` (compatibilidade), `portaria_registrar_botao_v2`, `portaria_marcar_offboarded` |
| Motor (service_role) | `portaria_reservar_acoes(limite, abandono_min)`, `portaria_encaminhar_problemas_expirados()` (30 min), `portaria_concluir_acao(acao, estado, wamid, erro)`, `portaria_cnpj_cache_obter`, `portaria_cnpj_cache_gravar`, `portaria_registrar_consulta_cnpj(sessao, cnpj_consultado, resultado, ...)` (a conclusão precisa devolver o CNPJ da ação; resultados de consultas antigas são ignorados) |
| Manutenção (service_role) | `portaria_expirar_sessoes()`, `portaria_limpar_retencao()` |
| Tela (dono; o comando Rust confere a sessão e passa a empresa da sessão) | `portaria_encerrar_sessao(empresa, sessao, perfil)`. Concorrentes, assuntos, contatos e configuração são lidos e gravados direto pelos comandos de `commands/portaria.rs` |

As funções de entrada (`portaria_registrar_*`) devolvem o `resultado`, a `sessao_id` e a `acao` enfileirada. Valores de `resultado`: `NUMERO_DESCONHECIDO`, `INVALIDA`, `DUPLICADO`, `HUMANO`, `OBSERVACAO`, `NOVA_SESSAO`, `REGISTRADA`, `ENCAMINHADA` e, só nas respostas de Flow e botões, também `TOKEN_INVALIDO`, `SEM_SESSAO`, `PEDIR_CNPJ`, `CONSULTAR_CNPJ`, `CONFIRMAR_EMPRESA`, `MENU_ASSUNTO` e `REENVIAR_FLOW`.

O `flow_token` é gerado na reserva das ações com Flow e devolvido só ali. A sessão guarda apenas o sha256 dos últimos 5 tokens. A reserva também devolve o destino (o número como veio da Meta), o `phone_number_id`, o `flow_id`, o protocolo e o payload. Nos menus, o payload já vem com a lista de assuntos ativos (`id` = `assunto:<codigo>`).

Todas as funções usam `SET search_path = pg_catalog, public`. `EXECUTE` foi revogado de PUBLIC, anon, authenticated e service_role. Só as RPCs de webhook, motor e manutenção são concedidas a service_role. Toda entrada é deduplicada por `wamid` e trava a conversa (empresa + número) com `pg_advisory_xact_lock`. Quando uma operação também trava a sessão, a ordem é advisory da conversa antes da linha da sessão; a reserva trava a ação entre essas duas etapas e mantém `SKIP LOCKED`. Os dois lotes (`portaria_reservar_acoes` e `portaria_expirar_sessoes`) percorrem as conversas em ordens diferentes; por isso usam `portaria_tentar_travar_conversa` (`pg_try_advisory_xact_lock`, sem espera) e pulam a conversa ocupada para a próxima rodada, o que evita deadlock entre lotes. As RPCs unitárias (webhook, conclusão, encerramento) continuam esperando pelo lock com `portaria_travar_conversa`. Um eco da equipe que chega após o prazo da sessão aberta (antes da varredura) expira a sessão antiga, mas fica registrado no instante do encerramento e põe a conversa seguinte em atendimento humano. Se a consulta de CNPJ volta enquanto a sessão está humana por um eco provisório do próprio bot, a confirmação é enfileirada quando a saudação conclui e a sessão é restaurada, ou quando a própria consulta conclui por último (`portaria_recuperar_confirmacao`). Se a mensagem do cliente chega depois de um eco sem sessão (a do envio já encerrada) e antes da conclusão desse envio, a sessão substituta nasce humana provisória (`estado_antes_eco = 'NOVA'`), o eco passa a pertencer a ela e a mensagem fica guardada; a conclusão reclassifica o eco, restaura a sessão e reprocessa a mensagem (ou, se sobrou eco humano, descarta o buffer). Os momentos vindos da Meta são limitados por `LEAST(p_momento, statement_timestamp())`.

## Webhook (PR 2)

`supabase/functions/whatsapp-webhook/index.ts` serve os dois números; a lógica da portaria fica em `supabase/functions/_shared/portaria-webhook.ts`.

- **Separação:** para cada `metadata.phone_number_id`, o webhook chama `portaria_empresa_do_numero` (uma vez por pedido). Se o número é da portaria, todo o change vai só para as RPCs `portaria_*`; `whatsapp_webhook_registrar_status` e `_mensagem` do BMIBOT nunca são chamadas. Fora da portaria, o fluxo do BMIBOT é o mesmo de antes.
- **`messages` (número da portaria):** `statuses[]` é ignorado. `nfm_reply` → `portaria_registrar_resposta_flow` (JSON inválido vira objeto vazio; o banco responde `TOKEN_INVALIDO`). `button_reply`/`list_reply` com id → `portaria_registrar_botao`. O resto (texto, mídia, reação, etc.) → `portaria_registrar_entrada`, só com o tipo normalizado (`[a-z_]`, até 40; senão `outro`). O `wa_user_id` vem de `from_user_id` ou de `contacts[].user_id`.
- **`smb_message_echoes`:** só para número da portaria (outros são ignorados). Cada eco (`message_echoes[]`, ou `messages[]` como alternativa), inclusive `edit` e `revoke`, vai para `portaria_registrar_eco` com o destinatário em `to`.
- **`account_update`:** `ACCOUNT_OFFBOARDED` → `portaria_marcar_offboarded` (identificador: `phone_number_id`, `waba_id` ou o id da entrada; motivo curto sem dados pessoais). Outros eventos: 200 sem ação.
- **Disparo imediato do motor:** depois de gravar ao menos uma mensagem de cliente de um número da portaria (inclusive quando outra gravação do mesmo pedido falha e a resposta é 503), o webhook chama `POST /functions/v1/portaria-whatsapp` com corpo `{}`, autenticando com `x-processador-secret` = `ENVIO_WHATSAPP_PROCESSOR_SECRET` (32+ caracteres) ou, sem ele, `Authorization: Bearer` com a chave de serviço. O disparo segue por `EdgeRuntime.waitUntil` depois do 200 para a Meta (sem ele, espera no máximo 1,5 s) e qualquer falha só vai para o log, então a Meta nunca recebe erro por causa do motor. O job pg_cron de 1 minuto continua como rede de segurança; chamadas simultâneas são seguras porque `portaria_reservar_acoes` reserva com `FOR UPDATE SKIP LOCKED` e trava a conversa sem espera.
- **`history` e `smb_app_state_sync`:** descartados com 200, sem escrita, sem consulta ao banco e sem log.
- **Falha:** erro ao consultar o número ou gravar devolve 503 para a Meta reenviar (o banco deduplica por `wamid`). A assinatura `X-Hub-Signature-256` continua obrigatória. Nenhum telefone, texto ou segredo vai para log ou resposta.

## Motor de envio (PR 3)

`supabase/functions/portaria-whatsapp/index.ts` executa a fila da migration 0074. Chamadas POST exigem `Authorization: Bearer` com `PORTARIA_CRON_SECRET` ou `SUPABASE_SERVICE_ROLE_KEY`; as comparações usam SHA-256 em tempo constante. Sem segredo de execução e sem service role, responde 503; token inválido responde 401. O envio usa `WHATSAPP_PORTARIA_ACCESS_TOKEN` (fallback `WHATSAPP_ACCESS_TOKEN`) e `WHATSAPP_GRAPH_VERSION` (padrão `v21.0`).

Cada rodada expira sessões, reserva até 10 ações (configurável no JSON `limite`, máximo 50) e processa as reservas em sequência. `limpar_retencao: true` pede a limpeza de retenção nessa rodada. Consultas CNPJ usam o cache de 30 dias, BrasilAPI e ReceitaWS como fallback; os resultados são registrados pelas RPCs próprias. Mensagens são montadas em `supabase/functions/_shared/portaria-textos.ts` sem emojis. Falhas HTTP são concluídas como `FALHOU`; falhas de rede durante o envio ficam `INCERTA` para não duplicar uma mensagem possivelmente enviada. O JSON de resposta contém apenas contadores, sem números ou tokens.

O deploy fica fora da seleção automática do workflow. A função só é publicada quando o nome `portaria-whatsapp` é pedido no disparo manual, depois das migrations necessárias. O teste `src/public-status/portaria-whatsapp-function.test.ts` cobre autorização, fila, textos, consultas e estados de envio.

## Tela no AutoOS (PR 4)

Menu › Atendimento › **Portaria Digital** (`/portaria`, `src/pages/Portaria.tsx`, abas em `src/components/portaria/`, dados por `src/hooks/usePortaria.ts`, rótulos e horário em `src/lib/portaria.ts`). A rota pede sessão desbloqueada; a empresa e o perfil vêm da sessão e os comandos Rust (`commands/portaria.rs`) conferem os dois de novo.

- **Atendimentos:** filtro por estado ("Abertas" = `NOVA`) e busca por protocolo, empresa, contato, CNPJ (com ou sem máscara) ou telefone. Cliente do AutoOS reconhecido pelo telefone que não preencheu o formulário (sem linha em `portaria_contatos`) aparece com o nome, a razão social e o CNPJ do cadastro em `clientes` (mesma empresa) e o nome de tratamento da sessão, e é achado por eles na busca. A lista e a aba Contatos atualizam ao vivo (gatilho `trg_avisar_mudanca` em `portaria_sessoes` e `portaria_contatos`, migration `0078`): webhook, motor, eco da equipe, outro computador e o aviso do sino recarregam em segundo plano (`segundo_plano`, sem renovar a sessão; uma falha mantém a lista). Cada linha mostra protocolo, estado, empresa/contato/CNPJ, assunto e responsáveis, as marcações (`CONCORRENTE` primeiro e em vermelho; CNPJ e cadastro em âmbar) e a última atividade. "Encerrar atendimento" (com confirmação) chama `portaria_encerrar_atendimento` para sessões que não estão `ENCERRADA` nem `EXPIRADA`. A lista vem em páginas de 100 (`portaria_listar_sessoes` com `limite` até 200 e `offset`; a tela pede 101 para saber se há mais): com mais atendimentos, aparece "Mostrando os N atendimentos mais recentes" e "Carregar mais". Trocar filtro ou busca e o botão Recarregar voltam à primeira página; a recarga ao vivo e a que segue "Encerrar atendimento" releem as páginas já abertas.
- **Assuntos e responsáveis:** edição em janela com contador do rótulo (24) e da descrição (72), responsáveis separados por vírgula, ordem e "Mostrar no menu". Salvar manda o `atualizado_em` do assunto carregado (`esperadoAtualizadoEm`); se outro computador salvou antes, aparece "Conflito de concorrência" com "Recarregar assunto", que relê a lista e reabre o formulário com a versão atual. Sem token o backend só insere assunto novo (`ON CONFLICT DO NOTHING`), nunca sobrescreve.
- **Concorrentes:** adicionar (CNPJ validado no backend, nome e observação) e remover. Aviso de que o cliente nunca vê a marcação. CNPJ, nome ou observação digitados e ainda não adicionados contam como "pela metade" para o aviso da página: trocar de aba, menu ou voltar perguntam "Sair sem salvar?" antes de descartar.
- **Contatos (LGPD):** busca e "Excluir contato (LGPD)", que pede o PIN com `DELETE_RECORDS` e uma confirmação explícita. Numa transação, apaga a linha de `portaria_contatos`, o nome de tratamento das sessões do contato (ou do mesmo número) e os campos de identidade copiados nos payloads das ações; as sessões ficam com `contato_id` nulo e só o número, até a retenção. A lista vem em páginas de 100 (`portaria_listar_contatos` com `limite` até 300 e `offset`, devolve `{ itens, tem_mais }`): com mais contatos, aparece "Mostrando os N contatos atualizados mais recentemente" e "Carregar mais". Mudar a busca volta à primeira página; a recarga ao vivo e a que segue uma exclusão releem as páginas já abertas.
- **Configuração e feriados:** "Portaria ativa" e "Modo observação" (com a situação resultante), `phone_number_id`, `waba_id`, `flow_id`, fuso, atraso, expiração, lembrete e retenção (mesmos limites da migration), horário por dia da semana (até 6 faixas; dias úteis iguais são gravados como `seg_sex`, senão cada dia com a sua chave) e lista de feriados. Erros do gatilho chegam traduzidos (número do envio central, horário ou fuso inválidos): o backend lê o erro original do banco antes de sanitizar e mantém o código `AUTOOS:DB:P0001#ref` na primeira linha.
- Editar assuntos, concorrentes e configuração exige `COMMUNICATION_SETTINGS`; excluir contato exige `DELETE_RECORDS`. A tela só esconde os botões: quem decide é o backend (`require_permission` em cada comando de gravação). Toda gravação bem-sucedida grava em `security_audit_log` o perfil, a empresa e o ID afetado, nunca dados do contato: `PORTARIA_CONFIG_UPDATED` (com `ativa` e `modo_observacao`), `PORTARIA_ASSUNTO_SAVED`, `PORTARIA_CONCORRENTE_ADDED`/`_REMOVED`, `PORTARIA_CONTATO_DELETED` e `PORTARIA_ATENDIMENTO_ENCERRADO`.
- A configuração usa trava otimista: a tela manda o `atualizado_em` que carregou e o backend só grava se a linha ainda é aquela (a primeira gravação é um INSERT que não sobrescreve). Se outro computador salvou antes, aparece "Conflito de concorrência" com "Recarregar configuração", em vez de, por exemplo, religar uma portaria que outra pessoa acabou de desligar.
- Configuração pela metade: trocar de aba, menu, Ctrl+K, voltar ou Esc perguntam "Sair sem salvar?" (`EscopoAvisoAoSair` na página; o formulário informa se está sujo).
- **Sino:** `PORTARIA_ENCAMINHADA` (porta, cor de conversa), `PORTARIA_ABANDONADA` (âmbar) e `PORTARIA_DESCONECTADA` (vermelho, fica até alguém fechar) levam o rótulo "Portaria"; "Abrir portaria" e o "Ver" do aviso marcam como lido e abrem `/portaria`. Por virem de `portal_alertas`, somem junto quando o perfil desliga os avisos do portal.
- Testes: `src/pages/Portaria.test.tsx` e `src/components/PortalAlertas.test.tsx`.

## Ativação (PR 5)

Artefatos versionados, sem nada publicado na Meta nem em produção. O passo a passo, a ordem de publicação, o rollback e o agendamento estão em `docs/PORTARIA_DIGITAL_ATIVACAO.md`.

- `docs/portaria/flow-triagem-bmi.json`: Flow estático (versão 6.0) com os campos `cnpj` (obrigatório, CNPJ ou CPF), `nome_contato` e `whatsapp_contato`, que `portaria_registrar_resposta_flow` lê. `sem_cnpj` saiu do JSON; a RPC ainda o aceita por compatibilidade.
- `docs/portaria/embedded-signup-coexistencia.html`: Embedded Signup v4 (`whatsapp_business_app_onboarding`, `sessionInfoVersion` 3); mostra `waba_id`, `phone_number_id` e `code`, sem segredo no navegador.
- `scripts/portaria-assinar-webhook.mjs`: assina `messages`, `smb_message_echoes` e `account_update` (`--dry-run` é o padrão; `--executar` chama a Graph API).

## LGPD e retenção

- O banco não guarda conteúdo de mensagem geral. Exceção: quando a sessão aguarda a pergunta de problema, guarda apenas a resposta textual aparada (até 1000 caracteres) em `portaria_sessoes.problema_descricao`; mídia e mensagens fora desse estado não são persistidas. A exclusão LGPD do contato limpa a descrição. Dos ecos da equipe ficam só o `wamid`, o número e o horário.
- `TECNICO` e `EQUIPAMENTOS` perguntam: “Para agilizar o seu atendimento, poderia descrever, em poucas palavras, qual é o problema?” A primeira resposta inválida (mídia ou texto vazio) repete a mesma frase; a segunda encaminha com `PROBLEMA_NAO_DESCRITO`. Se não houver resposta, `portaria-whatsapp` chama `portaria_encaminhar_problemas_expirados()` a cada rodada e encaminha após 30 minutos. A sessão continua sujeita à expiração normal.
- A 0081 adiciona `portaria_registrar_botao_v2` e `portaria_registrar_entrada_texto`; as RPCs antigas permanecem. Deploy gradual: aplicar a migration 0081 primeiro, depois publicar webhook e `portaria-whatsapp`; por último publicar o AutoOS Desktop que mostra a descrição e a remove na exclusão LGPD. O webhook novo depende das RPCs da 0081.
- `portaria_limpar_retencao()` apaga, por empresa, sessões, eventos e ações com mais de `retencao_meses` (padrão 12), o cache de CNPJ com mais de 30 dias e os contadores de protocolo antigos sem sessão daquele dia. Se um contador antigo já tiver sido removido, a próxima geração recompõe a sequência pelo maior sufixo de protocolo ainda retido. `portaria_contatos` fica enquanto houver relação comercial; a exclusão a pedido é feita pela tela (aba Contatos).
- **Agendamento:** nenhuma migration do repositório usa `cron.schedule`, e o ambiente de teste não tem pg_cron. Por isso, a 0074 não agenda nada. O motor (PR 3) chama `portaria_expirar_sessoes()` a cada rodada e `portaria_limpar_retencao()` uma vez por dia. Outra opção é agendar no Supabase com `cron.schedule('portaria-retencao', '17 3 * * *', 'SELECT public.portaria_limpar_retencao()')` e `cron.schedule('portaria-expirar', '*/5 * * * *', 'SELECT public.portaria_expirar_sessoes()')`, o que é uma ação em produção e depende do ok do Paulo.

## Numeração

A portaria começou na 0074; o CPF obrigatório é a 0080 a pergunta de problema é a 0081 e o CNPJ alfanumérico é a 0082, com 80 arquivos de migration nesta branch (`EXPECTED_MIGRATION_COUNT = 80`; 74, 78, 79, 80, 81 e 82 constam em `REQUIRED_PROMOTION_MIGRATIONS`). Nenhuma versão fica reservada para ela em `scripts/sqlx-reserved-migrations.txt`, que guarda só 45, 46 e 47. A 0074 não foi renumerada: a 0075, a 0076 e a 0077 entraram na `master` antes dela.

## Testes

`src-tauri/src/bin/test_portaria_digital.rs` (em `npm run qa:integrations:critical`) roda contra um PostgreSQL local descartável (`DATABASE_URL` em localhost). Ele aplica as migrations, reaplica a 0074 duas vezes e cobre todas as regras acima, com duas empresas, RLS e os papéis anon, authenticated e service_role.
