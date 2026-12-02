//! Focus City reads and edits (Life OS M6b): catalog with unlocks, a person's city, moving a
//! building, clearing a ruin.

use tonic::Status;

use super::city::{self, RUIN};
use super::{db_err, FocusBiz, Scope};
use crate::converters::building_to_pb;
use crate::manager::repository::BuildingRow;
use crate::manager::validate;
use crate::pb::service::focus as pb;

impl FocusBiz {
    fn city_on(&self) -> Result<(), Status> {
        if self.city {
            Ok(())
        } else {
            Err(Status::failed_precondition("Focus City is not turned on"))
        }
    }

    pub async fn get_catalog(
        &self,
        user_id: &str,
        r: pb::GetCatalogRequest,
    ) -> Result<pb::GetCatalogResponse, Status> {
        self.city_on()?;
        let scope = self.scope(user_id, &r.org_id).await?;
        let total = self
            .repo
            .total_focus_minutes(&scope.org_id, user_id)
            .await
            .map_err(db_err)?;
        let c = city::catalog();
        Ok(pb::GetCatalogResponse {
            version: c.version,
            total_minutes: total,
            block: city::BLOCK,
            min_minutes: city::MIN_PLANNED_MINUTES,
            groups: c.groups.iter().map(|g| g.key.clone()).collect(),
            templates: c
                .groups
                .iter()
                .flat_map(|g| {
                    g.tiers.iter().map(move |t| pb::CatalogTemplate {
                        key: t.key.clone(),
                        group_key: g.key.clone(),
                        tier: t.tier,
                        min_minutes: t.min_minutes,
                        width: t.width,
                        depth: t.depth,
                        unlock_minutes: t.unlock_minutes,
                        unlocked: t.unlock_minutes <= total,
                    })
                })
                .collect(),
        })
    }

    /// A member's city (any member may look; only its owner changes it).
    pub async fn get_city(
        &self,
        user_id: &str,
        r: pb::GetCityRequest,
    ) -> Result<pb::GetCityResponse, Status> {
        self.city_on()?;
        let scope = self.scope(user_id, &r.org_id).await?;
        let owner = if r.user_id.trim().is_empty() {
            user_id.to_string()
        } else {
            r.user_id.trim().to_string()
        };
        validate::id("user_id", &owner)?;
        let window = match (r.from.trim(), r.to.trim()) {
            ("", "") => None,
            (f, t) => Some(validate::window(f, t)?),
        };
        let rows = self
            .repo
            .list_buildings(&scope.org_id, &owner, window)
            .await
            .map_err(db_err)?;
        let built: Vec<&BuildingRow> = rows.iter().filter(|b| b.template_key != RUIN).collect();
        Ok(pb::GetCityResponse {
            minutes: built.iter().map(|b| b.minutes).sum(),
            count: built.len() as i32,
            ruins: (rows.len() - built.len()) as i32,
            buildings: rows.iter().map(building_to_pb).collect(),
        })
    }

    /// The caller's own building in an org they still belong to.
    async fn own_building(&self, user_id: &str, id: &str) -> Result<(BuildingRow, Scope), Status> {
        self.city_on()?;
        validate::id("id", id)?;
        let b = self
            .repo
            .get_building(id)
            .await
            .map_err(db_err)?
            .filter(|b| b.user_id == user_id)
            .ok_or_else(|| Status::not_found("building not found"))?;
        let scope = self.scope(user_id, &b.org_id).await?;
        Ok((b, scope))
    }

    pub async fn move_building(
        &self,
        user_id: &str,
        r: pb::MoveBuildingRequest,
    ) -> Result<pb::Building, Status> {
        let (b, _) = self.own_building(user_id, &r.id).await?;
        if r.x.abs() > 10_000 || r.y.abs() > 10_000 {
            return Err(Status::invalid_argument("that lot is too far out"));
        }
        if !self
            .repo
            .move_building(&b, r.x, r.y)
            .await
            .map_err(db_err)?
        {
            return Err(Status::failed_precondition(
                "those lots are taken or cross a road",
            ));
        }
        Ok(building_to_pb(&BuildingRow {
            x: r.x,
            y: r.y,
            ..b
        }))
    }

    /// Ruins only: buildings stay (they are the record of the work).
    pub async fn clear_ruin(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<pb::ClearRuinResponse, Status> {
        let (b, _) = self.own_building(user_id, id).await?;
        if b.template_key != RUIN {
            return Err(Status::failed_precondition("only ruins can be cleared"));
        }
        let cleared = self
            .repo
            .clear_building(&b.id, self.now_ts())
            .await
            .map_err(db_err)?;
        Ok(pb::ClearRuinResponse { cleared })
    }
}
