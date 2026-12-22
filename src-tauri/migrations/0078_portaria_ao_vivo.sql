-- Portaria Digital (PR 4): a lista de atendimentos e a de contatos atualizam ao vivo.
-- Mesmo gatilho das outras listas (0055): avisa `autoos_mudancas` com empresa, tabela, ID e
-- operação, sem dado do contato. Webhook, motor, eco da equipe e encerramento mexem em
-- portaria_sessoes; o formulário e a exclusão LGPD mexem em portaria_contatos.
DROP TRIGGER IF EXISTS trg_avisar_mudanca ON public.portaria_sessoes;
CREATE TRIGGER trg_avisar_mudanca AFTER INSERT OR UPDATE OR DELETE ON public.portaria_sessoes
    FOR EACH ROW EXECUTE FUNCTION public.avisar_mudanca();

DROP TRIGGER IF EXISTS trg_avisar_mudanca ON public.portaria_contatos;
CREATE TRIGGER trg_avisar_mudanca AFTER INSERT OR UPDATE OR DELETE ON public.portaria_contatos
    FOR EACH ROW EXECUTE FUNCTION public.avisar_mudanca();
