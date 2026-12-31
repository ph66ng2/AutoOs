# Portaria digital: ativação no BMIBOT (PR 5)

Passo a passo para ligar a Portaria Digital diretamente no número já ativo do **BMIBOT** (`envio_whatsapp_config_empresa.cloud_phone_number_id`), sem coexistência, sem Embedded Signup v4, sem Tech Provider e sem mexer nos celulares da equipe (Suporte `0801`, Aline `4556` ou Medeiros).

Tudo aqui mexe em produção ou na Meta e **só começa com o ok explícito do Paulo**. Os artefatos deste PR são só arquivos versionados; nada foi publicado.

| Artefato | Para quê |
| --- | --- |
| `docs/portaria/flow-triagem-bmi.json` | WhatsApp Flow (versão 6.0, estático, sem endpoint) para colar no Flow Builder da WABA do BMIBOT |
| `scripts/portaria-assinar-webhook.mjs` | Inscreve o app do BMIBOT na WABA (`--dry-run` por padrão); a assinatura dos campos é conferida no App Dashboard |

## Pré-requisitos

- Número do BMIBOT já ativo na WhatsApp Cloud API (`envio_whatsapp_config_empresa.cloud_phone_number_id`) com webhook apontando para `whatsapp-webhook`.
- Política de privacidade publicada e informada no app da Meta. Ela deve dizer que a portaria usa CNPJ, nome e WhatsApp do contato apenas para o atendimento, sem guardar o conteúdo das mensagens.
- Acesso ao Supabase de produção e ao painel da Meta (WhatsApp Manager da WABA do BMIBOT) com a conta administradora.
- Versão do AutoOS desktop com a tela **Portaria** (abas Configuração e **Assuntos e responsáveis**, PR 4 da pilha) já instalada, necessária para configurar a portaria antes da observação ou da ativação.

## Ordem de publicação

Cada passo só começa depois do anterior.

1. **Migrations 0074–0080.** Aplicadas pelo fluxo normal de migrations (0078 ao vivo, 0079 sem cartão, 0080 CNPJ ou CPF obrigatório). A portaria nasce com `ativa = false` e `modo_observacao = true`. Os assuntos padrão já nascem com o WhatsApp de encaminhamento da Aline BMI (`5571984214556`), Suporte BMI (`5571981650801`) e Medeiros (editável na tela).
2. **Deploy das funções** `whatsapp-webhook` e `portaria-whatsapp`, pelo workflow `deploy-edge-functions.yml` (disparo manual; `portaria-whatsapp` só é publicada quando o nome é pedido).
3. **Segredos no Supabase** (nunca no repositório):
   - `WHATSAPP_APP_SECRET` (app do BMIBOT), `WHATSAPP_ACCESS_TOKEN` (token do BMIBOT) e `WHATSAPP_WEBHOOK_VERIFY_TOKEN` — já ativos para o BMIBOT, reaproveitados sem precisar de um segundo app (se um dia houver segundo app/token, `WHATSAPP_PORTARIA_APP_SECRET` e `WHATSAPP_PORTARIA_ACCESS_TOKEN` funcionam como override opcional);
   - `PORTARIA_CRON_SECRET` (valor aleatório longo, usado pelo agendador);
   - `WHATSAPP_GRAPH_VERSION`, se quiser fixar a versão.
4. **Criar e publicar o Flow na WABA do BMIBOT.** No WhatsApp Manager: Flows > Criar > JSON, colar `docs/portaria/flow-triagem-bmi.json`, conferir a pré-visualização (limites de caracteres e `init-value` do WhatsApp), publicar e anotar o `flow_id`. O texto de privacidade é genérico; ajuste-o à identidade configurada da empresa antes de publicar. Os nomes dos campos do JSON (`cnpj`, `nome_contato`, `whatsapp_contato`) são o contrato com `portaria_registrar_resposta_flow` (`cnpj` obrigatório, CNPJ de 14 posições, com ou sem letras, ou CPF de 11 dígitos; `sem_cnpj` saiu do Flow e só permanece na RPC por compatibilidade); a tela inicial se chama `EMPRESA` e recebe `whatsapp_padrao`, como o motor envia. Não renomeie. Republish o Flow se a versão publicada ainda tiver `sem_cnpj` ou CNPJ opcional.
5. **Conferir assinatura do webhook na WABA do BMIBOT.** No App Dashboard > Webhooks > WhatsApp Business Account, confirme que o campo `messages` está assinado e apontando para `whatsapp-webhook`. Caso precise confirmar ou refazer a inscrição do app na WABA:

   ```bash
   WABA_ID=<waba_id> SYSTEM_USER_TOKEN=<token> node scripts/portaria-assinar-webhook.mjs            # simulação
   WABA_ID=<waba_id> SYSTEM_USER_TOKEN=<token> node scripts/portaria-assinar-webhook.mjs --executar # assina
   ```

   O script apenas inscreve o app na WABA; não configura nem verifica os campos no app. Confirme ambos os níveis no painel. O token fica apenas no ambiente e nunca é impresso. `history` e `smb_app_state_sync` ficam de fora: a portaria não guarda conteúdo de mensagem nem contatos, e o webhook os descartaria com 200 de qualquer forma.
6. **Configurar a portaria no AutoOS** (Portaria > Configuração): informe o mesmo `phone_number_id` já configurado no BMIBOT (`envio_whatsapp_config_empresa.cloud_phone_number_id`), o `waba_id` e o `flow_id` publicado no passo 4. Revise os números de encaminhamento na aba **Assuntos e responsáveis** (link `wa.me` com protocolo). Continue com `ativa = false`.
7. **Modo observação.** Ligue `ativa = true` mantendo `modo_observacao = true` para validar sem responder ninguém. Confira: respostas citando aviso de OS continuam entrando na OS do BMIBOT, status de entrega do BMIBOT seguem normais e mensagens gerais criam sessões na Portaria.
8. **Agendamento** (veja abaixo) já configurado e funcionando antes de sair da observação.
9. **Ativar de verdade:** `modo_observacao = false`, com o ok do Paulo. Acompanhe as primeiras horas e valide o recebimento do protocolo + link `wa.me` (sem cartão de contato).

## Agendamento sugerido

O motor precisa de uma chamada por minuto; ele já expira sessões a cada rodada.

- **Agendador com intervalo de um minuto**: use `pg_cron` com `pg_net`, um cron/systemd no servidor ou Cloudflare Cron Triggers configurado para cada minuto. Envie a cada minuto `POST https://<projeto>.supabase.co/functions/v1/portaria-whatsapp` com `Authorization: Bearer <PORTARIA_CRON_SECRET>`, `Content-Type: application/json` e corpo `{}`. GitHub Actions não serve para essa frequência: `on.schedule` tem intervalo mínimo de cinco minutos.
- **Limpeza diária**: agende uma vez de madrugada o mesmo POST com esses headers e corpo `{"limpar_retencao": true}`. Se preferir, GitHub Actions pode cuidar somente dessa tarefa diária. Com `pg_cron`, também é possível executar diretamente `cron.schedule('portaria-retencao', '17 3 * * *', 'SELECT public.portaria_limpar_retencao()')`; guarde o segredo no Vault do Supabase, não no texto do comando.
- `pg_cron` pode executar `cron.schedule('portaria-expirar', '*/5 * * * *', 'SELECT public.portaria_expirar_sessoes()')` para a expiração complementar de sessões; o motor já expira sessões a cada rodada por minuto.
- Use um só caminho para a limpeza diária, para não rodá-la em duplicidade.

## Rollback imediato

Do mais rápido ao mais completo. Qualquer um deles dispensa deploy e mantém o BMIBOT (avisos de OS) funcionando normalmente.

1. **Parar o bot:** `ativa = false` em `portaria_config` (pela tela da portaria ou pelo banco). A reserva passa a cancelar tudo que estiver na fila.
2. **Voltar a só observar:** `modo_observacao = true`.
3. **Parar o envio da portaria:** parar o agendador de `portaria-whatsapp`.

Depois de um rollback, sessões abertas ficam como estão e expiram sozinhas (`sessao_expira_horas`).

## Verificação

- `scripts/portaria-assinar-webhook.mjs` sem `--executar` nunca faz chamada de rede.
- `src/public-status/portaria-ativacao-artefatos.test.ts` confere o JSON do Flow (campos, ausência de emojis e de segredos) e o comportamento seguro do script.
