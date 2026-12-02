-- Perfis criados antes do multi-tenant (0001; a coluna empresa_id veio nula em 0014) nunca
-- receberam empresa. O seletor de login e a recuperação de PIN só enxergam perfis de empresa
-- ativa, então um administrador legado ficaria preso fora do app.
--
-- Regra: com EXATAMENTE UMA empresa ativa (mesma definição de `empresa_ativa_do_perfil_sql!`
-- em commands/auth.rs: LOWER(status) = 'ativo'), os perfis sem empresa passam a pertencer a
-- ela. Com zero ou várias empresas ativas não há como saber a quem pertencem: nada muda e a
-- migration não falha (a regularização continua sendo feita pelo administrador no app).
-- Idempotente: perfis que já têm empresa nunca são tocados; a segunda execução não encontra
-- linhas com empresa_id nulo.
DO $$
DECLARE
    v_ativas INTEGER;
    v_empresa_id INTEGER;
    v_sem_empresa INTEGER;
    v_vinculados INTEGER;
BEGIN
    SELECT COUNT(*) INTO v_sem_empresa FROM security_profiles WHERE empresa_id IS NULL;
    IF v_sem_empresa = 0 THEN
        RETURN;
    END IF;

    SELECT COUNT(*), MIN(id) INTO v_ativas, v_empresa_id
      FROM empresas
     WHERE LOWER(status) = 'ativo';

    IF v_ativas <> 1 THEN
        RAISE NOTICE 'Migration 0067: % perfil(is) sem empresa mantido(s) como estão, pois há % empresa(s) ativa(s) (o backfill exige exatamente uma). Vincule-os pela regularização no app.',
            v_sem_empresa, v_ativas;
        RETURN;
    END IF;

    UPDATE security_profiles
       SET empresa_id = v_empresa_id,
           atualizado_em = CURRENT_TIMESTAMP
     WHERE empresa_id IS NULL;
    GET DIAGNOSTICS v_vinculados = ROW_COUNT;

    RAISE NOTICE 'Migration 0067: % perfil(is) legado(s) vinculado(s) à empresa ativa %.', v_vinculados, v_empresa_id;
END
$$;
