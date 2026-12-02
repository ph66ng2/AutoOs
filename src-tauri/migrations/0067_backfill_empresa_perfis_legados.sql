-- ═══════════════════════════════════════════════════════════════════════════════
-- 0067_backfill_empresa_perfis_legados.sql
-- ═══════════════════════════════════════════════════════════════════════════════
-- Perfis criados antes da 0014 (o administrador da 0001) ficaram com empresa_id NULL.
-- O login e a recuperação de PIN só enxergam perfis de empresa ATIVA (mesma definição
-- de `empresa_ativa_do_perfil_sql!` em commands/auth.rs: LOWER(status) = 'ativo'), e a
-- regularização exige um administrador já autenticado. Sem esta migration, uma instalação
-- com um único administrador legado não consegue entrar nem recuperar o PIN.
--
-- Regra: com EXATAMENTE UMA empresa ativa, os perfis sem empresa passam a pertencer a ela.
-- Com zero ou várias empresas ativas nada muda (não há como saber o dono) e a migration
-- NÃO falha: o aviso fica no log, e a regularização continua manual
-- (`vincular_perfil_ativo_empresa`). Perfis que já têm empresa não são tocados.
-- Idempotente: a segunda execução não encontra perfil sem empresa. Sem DDL, sem NOT NULL.

DO $$
DECLARE
    v_ativas INTEGER;
    v_empresa_id INTEGER;
    v_pendentes INTEGER;
    v_vinculados INTEGER;
BEGIN
    SELECT COUNT(*) INTO v_pendentes FROM security_profiles WHERE empresa_id IS NULL;
    IF v_pendentes = 0 THEN
        RETURN;
    END IF;

    SELECT COUNT(*), MIN(id) INTO v_ativas, v_empresa_id
      FROM empresas
     WHERE LOWER(status) = 'ativo';

    IF v_ativas <> 1 THEN
        RAISE NOTICE '0067: % perfil(is) sem empresa mantido(s) como estão: há % empresa(s) ativa(s) (o backfill exige exatamente 1). Vincule manualmente.',
            v_pendentes, v_ativas;
        RETURN;
    END IF;

    UPDATE security_profiles
       SET empresa_id = v_empresa_id,
           atualizado_em = CURRENT_TIMESTAMP
     WHERE empresa_id IS NULL;
    GET DIAGNOSTICS v_vinculados = ROW_COUNT;
    RAISE NOTICE '0067: % perfil(is) sem empresa vinculado(s) à única empresa ativa (id %).',
        v_vinculados, v_empresa_id;
END $$;
