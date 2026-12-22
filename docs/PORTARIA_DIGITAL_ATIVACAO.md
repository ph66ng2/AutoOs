# Portaria digital: ativação (PR 5)

Passo a passo para ligar a portaria no número do suporte (0801) em coexistência. Tudo aqui mexe em produção ou na Meta e **só começa com o ok explícito do Paulo**. Os artefatos deste PR são só arquivos versionados; nada foi publicado.

| Artefato | Para quê |
| --- | --- |
| `docs/portaria/flow-triagem-bmi.json` | WhatsApp Flow (versão 6.0, estático, sem endpoint) para colar no Flow Builder |
| `docs/portaria/embedded-signup-coexistencia.html` | Página do Embedded Signup v4 (coexistência); `app_id` e `config_id` são digitados na hora |
| `scripts/portaria-assinar-webhook.mjs` | Assina o app na WABA (`--dry-run` por padrão); a assinatura dos campos é configurada no app |

## Pré-requisitos

- BMI aprovada como Tech Provider (verificação da empresa e App Review concluídos; ver o checklist do desenho, seção 10.1).
- Política de privacidade publicada e informada no app da Meta. Ela deve dizer que a portaria usa CNPJ, nome e WhatsApp do contato apenas para o atendimento, sem guardar o conteúdo das mensagens.
- App da Meta configurado com o caso de uso WhatsApp, separado do app do BMIBOT, e um `config_id` do Embedded Signup criado para coexistência.
- WhatsApp Business 2.24.17 ou superior no celular do suporte, em uso (cerca de 14 dias sem uso desconectam a coexistência).
- Acesso ao Supabase de produção e ao painel da Meta com a conta administradora da BMI.

## Ordem de publicação

Cada passo só começa depois do anterior.

1. **Migration 0074.** Aplicada pelo fluxo normal de migrations. A portaria nasce com `ativa = false` e `modo_observacao = true`.
2. **Deploy das funções** `whatsapp-webhook` e `portaria-whatsapp`, pelo workflow `deploy-edge-functions.yml` (disparo manual; `portaria-whatsapp` só é publicada quando o nome é pedido).
3. **Segredos no Supabase** (nunca no repositório):
   - `WHATSAPP_APP_SECRET` (app do BMIBOT), `WHATSAPP_PORTARIA_APP_SECRET` (app separado da portaria) e `WHATSAPP_WEBHOOK_VERIFY_TOKEN`. O webhook valida assinaturas dos dois apps; não substitua o segredo do BMIBOT;
   - `WHATSAPP_PORTARIA_ACCESS_TOKEN` (token de negócio do 0801, obtido no passo 5);
   - `PORTARIA_CRON_SECRET` (valor aleatório longo, usado pelo agendador);
   - `WHATSAPP_GRAPH_VERSION`, se quiser fixar a versão.
4. **Criar e publicar o Flow.** No WhatsApp Manager da WABA do 0801: Flows > Criar > JSON, colar `docs/portaria/flow-triagem-bmi.json`, conferir a pré-visualização (limites de caracteres e `init-value` do WhatsApp), publicar e anotar o `flow_id`. O texto de privacidade é genérico; ajuste-o à identidade configurada da empresa antes de publicar. Os nomes dos campos do JSON (`cnpj`, `sem_cnpj`, `nome_contato`, `whatsapp_contato`) são o contrato com `portaria_registrar_resposta_flow`; a tela inicial se chama `EMPRESA` e recebe `whatsapp_padrao`, como o motor envia. Não renomeie.
5. **Embedded Signup v4 com janela de 24 horas.**
   1. Hospede a página `embedded-signup-coexistencia.html` (ou abra-a localmente por um servidor estático) e, se a Meta exigir, cadastre o domínio nas configurações do app.
   2. Com a conta administradora, informe `app_id` e `config_id`, clique em "Conectar" e siga o fluxo no celular do suporte: informar o 0801, "Connect", "Connect to the Business Platform", "Confirm" e o código de verificação.
   3. A página mostra `waba_id`, `phone_number_id` e `code`. Troque o `code` por token de negócio **no servidor**, com o `app_secret` (nunca no navegador). O código vale uma vez e por pouco tempo.
   4. Assine o app na WABA (passo 6). **Não** chame `/register`: o número já está registrado. Opcional: `GET /{phone_number_id}?fields=is_on_biz_app,platform_type` deve dar `true` e `CLOUD_API`.
   5. **Em até 24 horas** da ativação, peça a sincronização de contatos e de histórico (`POST /{phone_number_id}/smb_app_data`). Depois desse prazo é preciso desconectar e refazer. O conteúdo recebido é descartado.
   6. Pareie de novo o WhatsApp Web pelo QR Code e confira a extensão de nomes.
   7. Guarde o token do passo 3.
6. **Configurar e assinar o webhook.** No painel do app separado da portaria, aponte o webhook para a função `whatsapp-webhook` (URL de callback e `WHATSAPP_WEBHOOK_VERIFY_TOKEN`) e assine no nível do app os campos `messages`, `smb_message_echoes` e `account_update` para `whatsapp_business_account` (App Dashboard > Webhooks > WhatsApp Business Account). Isso é uma assinatura distinta da inscrição da WABA feita pelo script abaixo. Verifique no painel que os três campos estão inscritos antes de continuar. `smb_message_echoes` é necessário para o bot ceder à equipe. Depois, na máquina de quem tem o token:

   ```bash
   WABA_ID=<waba_id> SYSTEM_USER_TOKEN=<token> node scripts/portaria-assinar-webhook.mjs            # simulação
   WABA_ID=<waba_id> SYSTEM_USER_TOKEN=<token> node scripts/portaria-assinar-webhook.mjs --executar # assina
   ```

   O script apenas inscreve o app na WABA; não configura nem verifica os campos no app. Confirme ambos os níveis no painel. O token fica apenas no ambiente e nunca é impresso. `history` e `smb_app_state_sync` ficam de fora: a portaria não guarda conteúdo de mensagem nem contatos, e o webhook os descartaria com 200 de qualquer forma.
7. **Configurar a portaria no AutoOS** (`portaria_config`): `phone_number_id`, `waba_id` e `flow_id`. O número não pode ser o do BMIBOT (o banco recusa). Continue com `ativa = false`.
8. **Desligar a saudação e a ausência automáticas** do app do 0801, para não competir com o bot.
9. **Modo observação.** Ligue `ativa = true` mantendo `modo_observacao = true` por alguns dias. O banco registra e classifica, mas não envia nada. Confira: sessões nascendo, ecos da equipe movendo para `EM_ATENDIMENTO_HUMANO`, nenhuma mensagem enviada ao cliente, alertas coerentes.
10. **Agendamento** (veja abaixo) já configurado e funcionando antes de sair da observação.
11. **Ativar de verdade:** `modo_observacao = false`, com o ok do Paulo. Acompanhe as primeiras horas.

## Agendamento sugerido

O motor precisa de uma chamada por minuto; ele já expira sessões a cada rodada.

- **Agendador com intervalo de um minuto**: use `pg_cron` com `pg_net`, um cron/systemd no servidor ou Cloudflare Cron Triggers configurado para cada minuto. Envie a cada minuto `POST https://<projeto>.supabase.co/functions/v1/portaria-whatsapp` com `Authorization: Bearer <PORTARIA_CRON_SECRET>`, `Content-Type: application/json` e corpo `{}`. GitHub Actions não serve para essa frequência: `on.schedule` tem intervalo mínimo de cinco minutos.
- **Limpeza diária**: agende uma vez de madrugada o mesmo POST com esses headers e corpo `{"limpar_retencao": true}`. Se preferir, GitHub Actions pode cuidar somente dessa tarefa diária. Com `pg_cron`, também é possível executar diretamente `cron.schedule('portaria-retencao', '17 3 * * *', 'SELECT public.portaria_limpar_retencao()')`; guarde o segredo no Vault do Supabase, não no texto do comando.
- `pg_cron` pode executar `cron.schedule('portaria-expirar', '*/5 * * * *', 'SELECT public.portaria_expirar_sessoes()')` para a expiração complementar de sessões; o motor já expira sessões a cada rodada por minuto.
- Use um só caminho para a limpeza diária, para não rodá-la em duplicidade.

## Rollback imediato

Do mais rápido ao mais completo. Qualquer um deles dispensa deploy.

1. **Parar o bot:** `ativa = false` em `portaria_config` (pela tela da portaria ou pelo banco). A reserva passa a cancelar tudo que estiver na fila.
2. **Voltar a só observar:** `modo_observacao = true`.
3. **Cortar a entrada:** desassinar o app da WABA (`DELETE /{waba_id}/subscribed_apps`) ou retirar `messages` da assinatura. O número continua funcionando normalmente no app do celular.
4. **Cortar o envio:** apagar `WHATSAPP_PORTARIA_ACCESS_TOKEN` ou parar o agendador.
5. **Desconectar a coexistência:** pelo app WhatsApp Business no celular (aviso de que isso encerra o uso da API no número).

Depois de um rollback, sessões abertas ficam como estão e expiram sozinhas (`sessao_expira_horas`).

## Verificação

- `scripts/portaria-assinar-webhook.mjs` sem `--executar` nunca faz chamada de rede.
- `src/public-status/portaria-ativacao-artefatos.test.ts` confere o JSON do Flow (campos, ausência de emojis e de segredos) e o comportamento seguro do script.
