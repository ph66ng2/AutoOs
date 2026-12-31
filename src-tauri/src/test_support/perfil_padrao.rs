//! Troca do perfil de segurança padrão, exclusiva para binários de integração.
//!
//! O índice único `ux_security_profiles_single_default_active` (migration 0002)
//! não é adiável. Um único `UPDATE ... SET is_default = (id = $1)` pode marcar o
//! perfil novo antes de desmarcar o anterior e violar o índice. Aqui a troca é
//! feita em dois passos na mesma transação: primeiro desmarca o padrão atual,
//! depois marca o novo, e só então faz commit.

use sqlx::PgPool;

/// Torna `profile_id` o único perfil ativo padrão. O resultado é o mesmo do
/// antigo `SET is_default = (id = $1) WHERE ativo = true`: se o perfil não
/// estiver ativo, nenhum perfil ativo fica como padrão. Qualquer erro aborta a
/// transação (rollback no drop) e é devolvido ao chamador.
pub async fn definir_perfil_padrao(pool: &PgPool, profile_id: i32) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        "UPDATE security_profiles SET is_default = false, atualizado_em = NOW() \
         WHERE ativo = true AND is_default = true",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE security_profiles SET is_default = true, atualizado_em = NOW() \
         WHERE id = $1 AND ativo = true",
    )
    .bind(profile_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await
}
