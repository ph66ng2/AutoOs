// @vitest-environment node

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const raiz = process.cwd();
const ler = (caminho: string) => readFileSync(resolve(raiz, caminho), "utf8");

const EMOJI = /[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{FE0F}\u{200D}]/u;
const SEGREDO = /(sk-[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|EAA[A-Za-z0-9]{30,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|app_secret\s*[:=]\s*["'][^"']+["'])/;

function coletarNomes(no: unknown, nomes: Set<string>) {
  if (Array.isArray(no)) no.forEach((n) => coletarNomes(n, nomes));
  else if (no && typeof no === "object") {
    const objeto = no as Record<string, unknown>;
    if (typeof objeto.name === "string" && "type" in objeto) nomes.add(objeto.name);
    Object.values(objeto).forEach((v) => coletarNomes(v, nomes));
  }
}

describe("Flow da triagem", () => {
  const texto = ler("docs/portaria/flow-triagem-bmi.json");
  const flow = JSON.parse(texto);

  it("é JSON de Flow com telas terminais e os campos esperados pela RPC", () => {
    expect(flow.version).toBe("6.0");
    expect(flow.screens.map((t: { id: string }) => t.id)).toEqual(["EMPRESA", "CONTATO"]);
    const nomes = new Set<string>();
    coletarNomes(flow, nomes);
    for (const campo of ["cnpj", "sem_cnpj", "nome_contato", "whatsapp_contato"]) expect(nomes.has(campo)).toBe(true);
    const terminal = flow.screens.find((t: { terminal?: boolean }) => t.terminal);
    const payload = JSON.stringify(terminal);
    for (const campo of ["cnpj", "sem_cnpj", "nome_contato", "whatsapp_contato"]) expect(payload).toContain(`"${campo}":`);
  });

  it("recebe o número padrão na tela inicial, como o motor envia", () => {
    expect(flow.screens[0].data.whatsapp_padrao).toBeDefined();
    expect(ler("supabase/functions/_shared/portaria-textos.ts")).toContain('screen: "EMPRESA"');
  });

  it("mantém os rótulos de entrada dentro do limite de 20 caracteres e texto de privacidade sem marca fixa", () => {
    const entradas: Array<{ label: string }> = [];
    const coletar = (no: unknown) => {
      if (Array.isArray(no)) no.forEach(coletar);
      else if (no && typeof no === "object") {
        const obj = no as Record<string, unknown>;
        if (obj.type === "TextInput" && typeof obj.label === "string") entradas.push({ label: obj.label });
        Object.values(obj).forEach(coletar);
      }
    };
    coletar(flow);
    expect(entradas.length).toBe(3);
    for (const entrada of entradas) expect([...entrada.label].length).toBeLessThanOrEqual(20);
    const textoFlow = JSON.stringify(flow);
    expect(textoFlow).not.toMatch(/BMI\s*TAG/i);
    expect(textoFlow).toContain("empresa responsável");
  });

  it("não tem emojis nem segredos", () => {
    expect(EMOJI.test(texto)).toBe(false);
    expect(SEGREDO.test(texto)).toBe(false);
  });
});

describe("página do Embedded Signup", () => {
  const html = ler("docs/portaria/embedded-signup-coexistencia.html");

  it("usa a coexistência v4 e não embute app_id nem segredo", () => {
    expect(html).toContain("whatsapp_business_app_onboarding");
    expect(html).toContain('sessionInfoVersion: "3"');
    expect(html).toContain("FINISH_WHATSAPP_BUSINESS_APP_ONBOARDING");
    expect(html).not.toMatch(/app_secret\s*[:=]/i);
    expect(html).not.toMatch(/appId:\s*["'][0-9]/);
    expect(SEGREDO.test(html)).toBe(false);
    expect(EMOJI.test(html)).toBe(false);
  });

  it("não fixa a marca da empresa e só habilita FB.login depois de preparar o SDK", () => {
    expect(html).not.toMatch(/BMI\s*TAG/i);
    expect(html).toContain('id="iniciar" type="button" disabled');
    expect(html).toContain('id="preparar"');
    expect(html).toContain('$("iniciar").disabled = false');
    expect(html).toContain('if (!sdkCarregado || !window.FB)');
    expect(html).toMatch(/if \(!sdkCarregado \|\| !window\.FB\)[\s\S]*?window\.FB\.login\(/);
    const handlerConectar = html.split('$("iniciar").addEventListener("click", function () {')[1];
    expect(handlerConectar).toBeDefined();
    expect(handlerConectar).not.toContain("carregarSdk(");
    expect(handlerConectar).toContain("window.FB.login(");
  });

  it("reabilita a preparação quando app_id ou versão mudam após o SDK ficar pronto", () => {
    expect(html).toContain('$(id).addEventListener("input", invalidarPreparacao)');
    expect(html).toContain('$(id).addEventListener("change", invalidarPreparacao)');
    expect(html).toMatch(/function invalidarPreparacao\(\)[\s\S]*?\$\("preparar"\)\.disabled = false/);
    expect(html).toMatch(/if \(appId !== sdkAppId \|\| versao !== sdkVersao\)[\s\S]*?\$\("preparar"\)\.disabled = false/);
  });
});

describe("agendamento do motor", () => {
  it("recomenda um agendador por minuto e limita GitHub Actions à rotina diária", () => {
    const docs = ler("docs/PORTARIA_DIGITAL_ATIVACAO.md");
    expect(docs).toContain("Cloudflare Cron Triggers");
    expect(docs).toContain("intervalo mínimo de cinco minutos");
    expect(docs).toContain("GitHub Actions pode cuidar somente dessa tarefa diária");
    const secao = docs.split("## Agendamento sugerido")[1]?.split("## Rollback imediato")[0] ?? "";
    expect(secao).not.toMatch(/GitHub Actions[^\n]*a cada minuto/i);
  });
});

describe("scripts/portaria-assinar-webhook.mjs", () => {
  const script = resolve(raiz, "scripts/portaria-assinar-webhook.mjs");
  const TOKEN = "token-falso-que-nunca-deve-aparecer-123";
  const ambiente = { PATH: process.env.PATH ?? "", WABA_ID: "123456789", APP_TOKEN: TOKEN };

  it("tem sintaxe válida", () => {
    const r = spawnSync(process.execPath, ["--check", script], { encoding: "utf8" });
    expect(r.status).toBe(0);
  });

  it("dry-run é o padrão: não chama a rede, mostra os campos e não imprime o token", () => {
    // Pré-carrega um fetch que derruba o processo, para provar que o dry-run não usa a rede.
    const codigo = `globalThis.fetch = () => { process.exit(99); }; process.argv[1] = ${JSON.stringify(script)}; await import(${JSON.stringify(`file://${script}`)});`;
    const r = spawnSync(process.execPath, ["--input-type=module", "-e", codigo], { encoding: "utf8", env: ambiente });
    expect(r.status).toBe(0);
    expect(r.stdout).toContain("dry-run");
    expect(r.stdout).toContain("não configura campos de webhook no app");
    expect(r.stdout).toContain("messages,smb_message_echoes,account_update");
    expect(r.stdout + r.stderr).not.toContain(TOKEN);
  });

  it("recusa ambiente sem WABA_ID ou token, sem imprimir segredo", () => {
    const r = spawnSync(process.execPath, [script], { encoding: "utf8", env: { PATH: process.env.PATH ?? "", APP_TOKEN: TOKEN } });
    expect(r.status).toBe(2);
    expect(r.stderr).toContain("WABA_ID");
    expect(r.stdout + r.stderr).not.toContain(TOKEN);
  });

  it("documenta a assinatura no app separada da inscrição na WABA", () => {
    const docs = ler("docs/PORTARIA_DIGITAL_ATIVACAO.md");
    expect(docs).toContain("WHATSAPP_PORTARIA_APP_SECRET");
    expect(docs).toContain("WHATSAPP_APP_SECRET` (app do BMIBOT)");
    expect(docs).toContain("App Dashboard > Webhooks > WhatsApp Business Account");
    expect(docs).toContain("não configura nem verifica os campos no app");
    expect(docs).toContain('`Content-Type: application/json` e corpo `{}`');
    expect(ler("supabase/functions/whatsapp-webhook/index.ts")).toContain("WHATSAPP_PORTARIA_APP_SECRET");
  });
});
