import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { PortalError, portalApi } from "./portal-api";
import type { PortalSession } from "./portal-session";
import { Manada } from "./Zebra";

function formatarDocumento(value: string) {
  const d = value.replace(/\D/g, "").slice(0, 14);
  if (d.length <= 11) {
    return d.replace(/(\d{3})(\d)/, "$1.$2").replace(/(\d{3})(\d)/, "$1.$2").replace(/(\d{3})(\d{1,2})$/, "$1-$2");
  }
  return d.replace(/^(\d{2})(\d)/, "$1.$2").replace(/^(\d{2})\.(\d{3})(\d)/, "$1.$2.$3")
    .replace(/\.(\d{3})(\d)/, ".$1/$2").replace(/(\d{4})(\d)/, "$1-$2");
}

/** Palavra destacada do título, trocando como na landing. Com movimento reduzido fica parada na primeira. */
const PALAVRAS = [
  { artigo: "suas", palavra: "impressoras" },
  { artigo: "seus", palavra: "leitores" },
  { artigo: "seus", palavra: "coletores" },
];
const TROCA_MS = 2400;

function PalavraGirando() {
  const [atual, setAtual] = useState(0);
  const [largura, setLargura] = useState<number>();
  const palavras = useRef<(HTMLSpanElement | null)[]>([]);
  // O destaque acompanha a largura renderizada; a troca de palavra continua animada no CSS.
  useLayoutEffect(() => {
    const el = palavras.current[atual];
    if (!el) return;
    const medir = () => setLargura(el.offsetWidth);
    medir();

    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(medir);
    observer?.observe(el);
    window.addEventListener("resize", medir);
    window.addEventListener("orientationchange", medir);
    document.fonts?.addEventListener("loadingdone", medir);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", medir);
      window.removeEventListener("orientationchange", medir);
      document.fonts?.removeEventListener("loadingdone", medir);
    };
  }, [atual]);
  useEffect(() => {
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const id = window.setInterval(() => setAtual((i) => (i + 1) % PALAVRAS.length), TROCA_MS);
    return () => window.clearInterval(id);
  }, []);
  return (
    <>
    <span className="portal-girando-artigo">{PALAVRAS[atual].artigo}</span>{" "}
    <span className="portal-marcado">
      <span className="portal-marcado-dot" />
      <span className="portal-girando" style={largura ? { width: largura } : undefined}>
        {PALAVRAS.map(({ palavra }, i) => (
          <span key={palavra} ref={(el) => { palavras.current[i] = el; }}
            className={`portal-girando-palavra${i === atual ? " is-atual" : ""}`}>{palavra}</span>
        ))}
      </span>
    </span>
    </>
  );
}

type Props = {
  aviso: string | null;
  onEntrou: (session: PortalSession) => void;
};

/** Entrada com CPF/CNPJ + senha criada pela equipe. Sem senha ou esqueceu: a equipe cria outra. */
export default function PortalLogin({ aviso, onEntrou }: Props) {
  const [documento, setDocumento] = useState("");
  const [senha, setSenha] = useState("");
  const [mostrarSenha, setMostrarSenha] = useState(false);
  const [busy, setBusy] = useState(false);
  const [erro, setErro] = useState<string | null>(null);

  const docDigits = documento.replace(/\D/g, "");
  const docValido = docDigits.length === 11 || docDigits.length === 14;

  const entrarComSenha = async (event: FormEvent) => {
    event.preventDefault();
    if (!docValido || !senha || busy) return;
    setBusy(true);
    setErro(null);
    try {
      const result = await portalApi.entrarSenha(docDigits, senha);
      onEntrou({ token: result.sessao, contato: result.contato, acesso: result.acesso, expiraEm: result.expiraEm });
    } catch (cause) {
      setErro(cause instanceof PortalError ? cause.message : "Não foi possível entrar agora.");
    } finally {
      setBusy(false);
    }
  };

  const campoDocumento = (
    <>
      <label htmlFor="portal-documento">CPF ou CNPJ</label>
      <input
        id="portal-documento"
        className="portal-input"
        inputMode="numeric"
        autoComplete="username"
        value={documento}
        onChange={(event) => setDocumento(formatarDocumento(event.target.value))}
        placeholder="00.000.000/0000-00"
      />
    </>
  );

  return (
    <>
    <div className="portal-hero">
      <h1 className="portal-hero-title" aria-label="Acompanhe suas impressoras, leitores e coletores">
        <span aria-hidden="true">Acompanhe <PalavraGirando /></span>
      </h1>
    </div>
    <Manada />
    <section className="status-card portal-login-card" aria-live="polite" aria-label="Entrar no portal">
      {aviso && <p className="notice-box" role="status">{aviso}</p>}

      <form className="portal-form" onSubmit={(event) => void entrarComSenha(event)} noValidate>
        <p className="portal-help">Entre com o CPF ou CNPJ do cadastro e a senha que a equipe BMI TAG criou para você.</p>
        {campoDocumento}
        <label htmlFor="portal-senha">Senha</label>
        <div className="portal-password">
          <input
            id="portal-senha"
            className="portal-input"
            type={mostrarSenha ? "text" : "password"}
            autoComplete="current-password"
            maxLength={72}
            value={senha}
            onChange={(event) => setSenha(event.target.value)}
          />
          <button className="link-button" type="button" onClick={() => setMostrarSenha((v) => !v)}
            aria-label={mostrarSenha ? "Ocultar senha" : "Mostrar senha"}>
            {mostrarSenha ? "Ocultar" : "Mostrar"}
          </button>
        </div>
        {erro && <p className="portal-error" role="alert">{erro}</p>}
        <button className="primary-button portal-full" type="submit" disabled={!docValido || !senha || busy}>
          {busy ? "Entrando…" : "Entrar"}
        </button>
        <p className="answer-hint">Não tem senha ou esqueceu? Peça à equipe BMI TAG uma nova.</p>
      </form>
    </section>
    </>
  );
}
