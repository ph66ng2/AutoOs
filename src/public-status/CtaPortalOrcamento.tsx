/** Login do Portal do Cliente na mesma página pública (`#/entrar`, ver `parseRoute`). */
export const PORTAL_LOGIN_HREF = "#/entrar";

/** WhatsApp da BMI Suporte, para quem ainda não tem senha do portal. */
export const WHATSAPP_SEM_SENHA_URL = "https://wa.me/5571981650801";

/**
 * Link individual (`#/c/<token>`) em AGUARDANDO_APROVACAO: o link só mostra a etapa, então
 * leva o cliente ao Portal do Cliente, onde o orçamento é visto e respondido com login.
 */
export function CtaPortalOrcamento() {
  return (
    <section className="portal-destaque is-aguardando" aria-label="Responder ao orçamento">
      <p className="portal-cta-texto">O orçamento está disponível no Portal do Cliente.</p>
      <a className="primary-button portal-link-button portal-cta-orcamento" href={PORTAL_LOGIN_HREF}>
        Entre no portal para ver e responder
      </a>
      <p className="portal-cta-sem-senha">
        <a href={WHATSAPP_SEM_SENHA_URL} target="_blank" rel="noopener noreferrer">
          Não tem senha? Fale com a equipe
        </a>
      </p>
    </section>
  );
}
