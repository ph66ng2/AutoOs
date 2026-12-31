# Modelos de WhatsApp para a Meta (Cloud API do BMIBOT)

A fila central (`supabase/functions/envio-whatsapp`) envia pela Cloud API um **modelo aprovado** com o componente `body` e os parâmetros na ordem definida em `src-tauri/src/commands/envio_whatsapp.rs`.

Este arquivo é o contrato: nome do modelo, ordem e quantidade de variáveis. O teste `modelos_do_contrato_batem_com_a_documentacao` (`envio_whatsapp.rs`) lê este arquivo e falha se o número de `{{n}}` de um modelo não bater com o número de parâmetros que o código envia.

## Modelos em uso

| Modelo | Evento (`tipo` na fila) | Quando | Parâmetros |
|--------|-------------------------|--------|------------|
| `os_aberta_v3` | `os_aberta` | OS criada (Nova entrada ou Balcão), com a Cloud API configurada | 3 |
| `orcamento_pronto_v3` | `orcamento_informativo` | Orçamento enviado **sem senha nova** do portal (qualquer destinatário: sem portal, Acompanhar ou Decidir) | 4 |
| `equipamento_pronto_v3` | `equipamento_pronto` | OS mudou para PRONTO | 3 |
| `mensagem_orcamento_v3` | `orcamento_venda` | Orçamento de venda (OI) enviado pela tela Vendas de insumos **fora** da janela de 24 h de atendimento | 3 |

O `tipo` do evento na fila (`orcamento_informativo`, `equipamento_pronto`, `os_aberta`) é separado do nome do modelo: o evento não mudou, só o modelo que o código escolhe.

## Configuração comum dos modelos novos

os modelos `orcamento_pronto_v3`, `equipamento_pronto_v3` e `os_aberta_v3` foram submetidos na Meta com:

- **Categoria:** Utilidade (`UTILITY`)
- **Idioma:** Português (BR), `pt_BR`
- **Cabeçalho:** nenhum
- **Rodapé:** `BMI Tag · seg a sex, 8h–12h e 13h–17h`
- **Botões (URL fixa, sem variável; o código não envia componente de botão):** "Acompanhar no site" → `https://status.bmitag.com.br` e "Fale com a gente" → `https://bmitag.com.br/suporte`.
- **Canal humano:** a Meta recusou botão URL direto para `wa.me`. O botão "Fale com a gente" abre a página de suporte do site da BMI (repositório `ph66ng2/lp-tag`, arquivo `suporte/index.html`), que leva ao WhatsApp da equipe, (71) 98165-0801, e ao e-mail. **A página precisa estar no ar antes da aprovação do modelo.** O texto dos modelos não traz o telefone.
- **Nomes:** a Meta não permite editar modelo PENDING nem reutilizar nome apagado por ~30 dias; por isso os nomes finais têm sufixo `_v3`. A primeira submissão (`orcamento_pronto`, `equipamento_pronto_v2`, `os_aberta`) foi apagada em 15/12/2026, antes da aprovação.

As variáveis aparecem na ordem `{{1}}`, `{{2}}`, … e a Meta recusa valor com quebra de linha, por isso cada parâmetro é uma linha só. Parâmetro vazio vira `-` no processador (a Meta recusa vazio).

## 1. `os_aberta_v3`

<!-- modelo:os_aberta_v3 -->
```
Olá, {{1}}! Seu equipamento {{2}} foi recebido pela BMI e abrimos a ordem de serviço {{3}}.

O próximo passo é a análise técnica. Enviaremos o orçamento por aqui assim que ele estiver pronto, e você pode acompanhar cada etapa pelo site, no botão abaixo.

Este número envia apenas avisos automáticos. Para falar com a nossa equipe, use o botão Fale com a gente.

Agradecemos a confiança.
```

| # | O que é | Exemplo para a Meta |
|---|---------|---------------------|
| 1 | Nome do destinatário (responsável com telefone, senão o cliente) | Maria Souza |
| 2 | Equipamento (marca e modelo) | Zebra GC420t |
| 3 | Número da OS, como a tela mostra | #1234 |

## 2. `orcamento_pronto_v3`

Substitui `orcamento_informativo` e `orcamento_portal` em todo envio **sem senha nova**.

<!-- modelo:orcamento_pronto_v3 -->
```
Olá, {{1}}! O orçamento do seu equipamento {{2}} está pronto: total de {{3}}, com prazo de {{4}}.

Você pode ver os detalhes pelo site, no botão abaixo. Para aprovar ou recusar, responda esta mensagem com a sua decisão e a nossa equipe registra. Se você já tem acesso ao Portal do Cliente, também pode decidir pelo site.

Este número envia apenas avisos automáticos. Para outros assuntos, use o botão Fale com a gente.

Agradecemos a confiança.
```

| # | O que é | Exemplo para a Meta |
|---|---------|---------------------|
| 1 | Nome do contato | Maria Souza |
| 2 | Equipamento | Zebra GC420t |
| 3 | Total do orçamento | R$ 1.250,00 |
| 4 | Prazo para aprovação | 29/10/2026 |

Mesma ordem e mesmos valores dos antigos `orcamento_informativo`/`orcamento_portal`.

## 3. `equipamento_pronto_v3`

Substitui `equipamento_pronto`.

<!-- modelo:equipamento_pronto_v3 -->
```
Olá, {{1}}! Seu equipamento {{2}} está pronto para retirada. Valor: {{3}}.

Confira os detalhes pelo site, no botão abaixo.

Este número envia apenas avisos automáticos. Para combinar a retirada ou tirar dúvidas, use o botão Fale com a gente.

Agradecemos a confiança.
```

| # | O que é | Exemplo para a Meta |
|---|---------|---------------------|
| 1 | Nome do destinatário | Maria Souza |
| 2 | Equipamento | Zebra GC420t |
| 3 | Valor a pagar (sem valor conhecido vai `-`) | R$ 350,00 |

## 5. `mensagem_orcamento_v3` (orçamento de venda, migration 0072)

Submetido em 15/12/2026 (id 1622793749534634, **PENDING** na data). Categoria Utilidade, `pt_BR`, sem cabeçalho, rodapé `BMI Tag · seg a sex, 8h–12h e 13h–17h` e **um** botão URL fixo "Fale com a gente" → `https://bmitag.com.br/suporte` (o código não envia componente de botão).

<!-- modelo:mensagem_orcamento_v3 -->
```
Olá, {{1}}. A BMI TAG enviou uma mensagem sobre o seu orçamento {{2}}: {{3}} Em caso de dúvidas, fale com a nossa equipe pelo botão abaixo.
```

| # | O que é | Exemplo para a Meta |
|---|---------|---------------------|
| 1 | Nome do contato do orçamento (senão o cliente) | Maria Souza |
| 2 | Número do orçamento (`OI-<n>`) | OI-12 |
| 3 | Mensagem personalizada da tela, normalizada | Segue o orçamento OI-12: 2x Ribbon 110x74; 1x Cabeça de impressão; Total: R$ 150,00 |

O parâmetro 3 é a mesma mensagem que a pessoa edita na tela, normalizada por `normalizarParametro` (`supabase/functions/_shared/whatsapp-orcamento-venda.ts`, usada no processador e na prévia): cada linha vira um trecho, marcadores de item (`- `, `• `) saem, linhas sem pontuação final ganham `; `, espaços repetidos viram um só. Se o corpo inteiro passar de 1023 caracteres, o parâmetro é cortado com `…` e a tela avisa que o texto foi resumido. Parâmetro vazio nunca vai: o pedido falha antes de chamar a Meta.

Dentro da janela de 24 h (o cliente escreveu para o número da empresa nas últimas 24 h) o modelo não é usado: vai a mensagem livre (`type: "text"`) com o texto exatamente como escrito. Ver `docs/FILA_ENVIOS_WHATSAPP.md`, "Orçamento de venda".

Enquanto o modelo não estiver aprovado, a Meta recusa o envio (132001 e afins): a tentativa termina `FALHOU` com "O modelo de orçamento não está aprovado ou disponível na Meta." e a tela oferece "Abrir no WhatsApp". O app não consulta a API de gerenciamento de modelos.

## 4. `orcamento_portal_v2` e `orcamento_portal_acompanhar_v2` (fora de uso)

Eram para transmitir **senha nova** do portal. A fila nunca leva a senha (o pedido com senha nova **não é enfileirado** e o técnico usa **Enviar manualmente**) e o envio direto do computador foi removido em 15/12/2026, então o código não monta mais estes modelos. Ficam aqui só como registro do que foi submetido; podem ser apagados na Meta:

<!-- modelo:orcamento_portal_v2 -->
```
Olá, {{1}}! O orçamento da empresa {{2}} para o equipamento {{3}} está pronto. Total: {{4}}. Prazo para aprovação: {{5}}. Para aceitar ou recusar, acesse o Portal das Impressoras em https://status.bmitag.com.br com o CPF/CNPJ {{6}} e a senha {{7}}. Guarde a senha e não a compartilhe.
```

<!-- modelo:orcamento_portal_acompanhar_v2 -->
```
Olá, {{1}}! O orçamento da empresa {{2}} para o equipamento {{3}} está pronto. Total: {{4}}. Prazo para aprovação: {{5}}. Você pode acompanhar no Portal das Impressoras em https://status.bmitag.com.br com o CPF/CNPJ {{6}} e a senha {{7}}. Para aprovar, responda APROVADO a esta mensagem.
```

| # | O que é | Exemplo para a Meta |
|---|---------|---------------------|
| 1 | Nome do contato | Maria Souza |
| 2 | Empresa (cliente) | Gráfica Exemplo Ltda |
| 3 | Equipamento | Zebra GC420t |
| 4 | Total do orçamento | R$ 1.250,00 |
| 5 | Prazo para aprovação | 29/10/2026 |
| 6 | CPF ou CNPJ do cadastro | 12.345.678/0001-90 |
| 7 | Senha do portal | K7mQ-9xRt-4wPz |


## Resposta do cliente ("responda esta mensagem")

O `orcamento_pronto_v3` promete só que **a equipe registra** a decisão. Quem recebe a resposta é o webhook (`supabase/functions/whatsapp-webhook` + `whatsapp_webhook_registrar_mensagem`, migration 0069), que **nunca aprova nem recusa sozinho**: grava a resposta em `comunicacoes` (`RESPOSTA_CLIENTE`) e cria o alerta `WHATSAPP_RECEBIDO` no sino. A equipe lê e registra a decisão na OS. A resposta é ligada à OS por:

1. **Mensagem citada** (o cliente usa "Responder" na mensagem): `context.id` = `wamid` de um envio central pela Cloud API. Vale para qualquer aviso da fila, inclusive `os_aberta` e `equipamento_pronto_v3`, e independe da etapa da OS.
2. **Telefone**, se não citou: só quando exatamente **uma** OS em `AGUARDANDO_APROVACAO` das empresas do número tem esse telefone (no envio central, no cadastro da OS ou num contato ativo do cliente).

Quando não liga: duas ou mais OS aguardando aprovação para o mesmo telefone (sem citar) geram alerta "sem OS identificada" com o aviso de ambiguidade; nenhuma OS aguardando gera alerta sem OS. Se o número da Cloud API for compartilhado por mais de uma empresa e a resposta não ligar a uma OS, ela é **ignorada** (nada é gravado). Um teste (`texto_do_orcamento_pronto_promete_so_o_registro_pela_equipe`) trava a frase do modelo e confere que a função do webhook não altera o status da OS.

## O que mudou no código

- `mensagem_informativo`: todo destinatário (sem portal, Acompanhar ou Decidir) usa `orcamento_pronto_v3` com os mesmos 4 parâmetros. Os `_v2` com senha nova saíram do código junto com o envio direto (Evolution).
- `mensagem_pronto`: usa `equipamento_pronto_v3` com os mesmos 3 parâmetros.
- `mensagem_os_aberta` e o tipo `os_aberta` da fila (migration 0070): ver `docs/FILA_ENVIOS_WHATSAPP.md`.
- A Edge Function `envio-whatsapp` não muda: ela lê o nome do modelo do payload da tentativa.

## Transição

1. **Antes do deploy deste código:** os modelos antigos (`orcamento_informativo`, `orcamento_portal`, `equipamento_pronto`) continuam aprovados e em uso. Os novos ficam `PENDING` sem efeito.
2. **Deploy só depois de os três modelos novos estarem aprovados.** Com um modelo novo ainda pendente, a Meta recusa o envio e a tentativa termina `FALHOU`; o técnico reenvia ou usa o contato manual.
3. **Pedidos antigos na fila:** o nome do modelo é gravado no `mensagem_payload` da tentativa quando o pedido é criado. Uma tentativa `PENDENTE` criada antes do deploy continua com o nome antigo, e isso é aceitável porque os modelos antigos seguem aprovados. A fila expira pendentes em 6 horas (`varrer_envios_whatsapp`).
4. **Depois do deploy e da fila esvaziada** (nenhuma tentativa `PENDENTE`/`PREPARANDO` com modelo antigo no payload), os modelos antigos podem ser apagados na Meta, **com o ok do Paulo**. Para conferir:

   ```sql
   SELECT COUNT(*) FROM envios_whatsapp_tentativas
   WHERE estado IN ('PENDENTE', 'PREPARANDO')
     AND mensagem_payload->>'template' IN ('orcamento_informativo', 'orcamento_portal', 'equipamento_pronto');
   ```

   Reenvio manual de um pedido antigo monta o payload de novo, já com o modelo novo.
