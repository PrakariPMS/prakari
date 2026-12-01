use rusqlite::params;

use crate::clinical::TargetProjection;
use crate::db::Db;

pub(super) fn carried(
    earlier: Vec<TargetProjection>,
    revised: Vec<TargetProjection>,
) -> Vec<TargetProjection> {
    if earlier
        .iter()
        .map(TargetProjection::place)
        .eq(revised.iter().map(TargetProjection::place))
    {
        earlier
    } else {
        revised
    }
}

pub(super) fn rewrite(
    db: &Db,
    owner_column: &str,
    owner_id: &str,
    earlier: &[TargetProjection],
    next: &[TargetProjection],
) -> rusqlite::Result<()> {
    if earlier == next {
        return Ok(());
    }
    db.conn().execute(
        &format!("DELETE FROM anatomical_target WHERE {owner_column} = ?1"),
        [owner_id],
    )?;
    let mut statement = db.conn().prepare_cached(&format!(
        "INSERT INTO anatomical_target \
         ({owner_column}, numbering_system, tooth, surfaces, region_kind, region, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
    ))?;
    for target in next {
        statement.execute(params![
            owner_id,
            target.numbering_system,
            target.tooth,
            target.surfaces,
            target.region_kind,
            target.region,
            target.last_event_id,
        ])?;
    }
    Ok(())
}
