import { createIcon } from "../create-icon"

/** Notas fiscais (folha com canto dobrado e linhas) */
export const NotasFiscaisIcon = createIcon("NotasFiscaisIcon", () => (
  <>
    <path d="M 6.4 2.6 h 7.7 l 5.5 5.5 v 11.55 a 1.75 1.75 0 0 1 -1.75 1.75 H 6.4 a 1.75 1.75 0 0 1 -1.75 -1.75 V 4.35 a 1.75 1.75 0 0 1 1.75 -1.75 z" stroke="none" style={{ fill: "var(--aic-body, currentColor)", fillOpacity: "var(--aic-body-opacity, 0.28)" }} />
    <path d="M 6.4 2.6 h 7.7 l 5.5 5.5 v 11.55 a 1.75 1.75 0 0 1 -1.75 1.75 H 6.4 a 1.75 1.75 0 0 1 -1.75 -1.75 V 4.35 a 1.75 1.75 0 0 1 1.75 -1.75 z" fill="none" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" style={{ stroke: "var(--aic-line, currentColor)", strokeOpacity: "var(--aic-line-opacity, 1)" }} />
    <path d="M 14.1 2.6 v 5.5 h 5.5" fill="none" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" style={{ stroke: "var(--aic-line, currentColor)", strokeOpacity: "var(--aic-line-opacity, 1)" }} />
    <path d="M 8.5 13.1 h 7 M 8.5 17 h 4.4" fill="none" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" style={{ stroke: "var(--aic-line, currentColor)", strokeOpacity: "var(--aic-line-opacity, 1)" }} />
  </>
))

export default NotasFiscaisIcon
