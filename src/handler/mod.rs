//! Thin gRPC handlers: read the caller from metadata, delegate to biz.

use std::sync::Arc;

use tonic::{Request, Response, Status};

use crate::manager::biz::FocusBiz;
use crate::manager::validate::user_id_from_metadata;
use crate::pb::service::focus as pb;
use crate::pb::service::focus::focus_service_server::FocusService;

pub struct FocusHandler {
    biz: Arc<FocusBiz>,
}

impl FocusHandler {
    pub fn new(biz: Arc<FocusBiz>) -> Self {
        Self { biz }
    }
}

#[tonic::async_trait]
impl FocusService for FocusHandler {
    async fn start_session(
        &self,
        r: Request<pb::StartSessionRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.start_session(&user, r.into_inner()).await?,
        ))
    }

    async fn get_current_session(
        &self,
        r: Request<pb::GetCurrentSessionRequest>,
    ) -> Result<Response<pb::CurrentSessionResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(self.biz.current_session(&user).await?))
    }

    async fn pause_session(
        &self,
        r: Request<pb::SessionIdRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.pause_session(&user, &r.into_inner().id).await?,
        ))
    }

    async fn resume_session(
        &self,
        r: Request<pb::SessionIdRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.resume_session(&user, &r.into_inner().id).await?,
        ))
    }

    async fn finish_session(
        &self,
        r: Request<pb::FinishSessionRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.finish_session(&user, r.into_inner()).await?,
        ))
    }

    async fn cancel_session(
        &self,
        r: Request<pb::SessionIdRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.cancel_session(&user, &r.into_inner().id).await?,
        ))
    }

    async fn list_sessions(
        &self,
        r: Request<pb::ListSessionsRequest>,
    ) -> Result<Response<pb::ListSessionsResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.list_sessions(&user, r.into_inner()).await?,
        ))
    }

    async fn get_focus_stats(
        &self,
        r: Request<pb::GetFocusStatsRequest>,
    ) -> Result<Response<pb::GetFocusStatsResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.focus_stats(&user, r.into_inner()).await?,
        ))
    }

    async fn list_habits(
        &self,
        r: Request<pb::ListHabitsRequest>,
    ) -> Result<Response<pb::ListHabitsResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.list_habits(&user, r.into_inner()).await?,
        ))
    }

    async fn create_habit(
        &self,
        r: Request<pb::CreateHabitRequest>,
    ) -> Result<Response<pb::Habit>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.create_habit(&user, r.into_inner()).await?,
        ))
    }

    async fn update_habit(
        &self,
        r: Request<pb::UpdateHabitRequest>,
    ) -> Result<Response<pb::Habit>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.update_habit(&user, r.into_inner()).await?,
        ))
    }

    async fn delete_habit(
        &self,
        r: Request<pb::DeleteHabitRequest>,
    ) -> Result<Response<pb::DeleteHabitResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.delete_habit(&user, &r.into_inner().id).await?,
        ))
    }

    async fn checkin(&self, r: Request<pb::CheckinRequest>) -> Result<Response<pb::Habit>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.checkin(&user, r.into_inner()).await?,
        ))
    }

    async fn get_habit_history(
        &self,
        r: Request<pb::GetHabitHistoryRequest>,
    ) -> Result<Response<pb::GetHabitHistoryResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.habit_history(&user, r.into_inner()).await?,
        ))
    }

    async fn abandon_session(
        &self,
        r: Request<pb::SessionIdRequest>,
    ) -> Result<Response<pb::Session>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.abandon_session(&user, &r.into_inner().id).await?,
        ))
    }

    async fn get_unseen_session(
        &self,
        r: Request<pb::GetUnseenSessionRequest>,
    ) -> Result<Response<pb::UnseenSessionResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(self.biz.unseen_session(&user).await?))
    }

    async fn mark_session_seen(
        &self,
        r: Request<pb::SessionIdRequest>,
    ) -> Result<Response<pb::MarkSessionSeenResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz
                .mark_session_seen(&user, &r.into_inner().id)
                .await?,
        ))
    }

    async fn get_catalog(
        &self,
        r: Request<pb::GetCatalogRequest>,
    ) -> Result<Response<pb::GetCatalogResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.get_catalog(&user, r.into_inner()).await?,
        ))
    }

    async fn get_city(
        &self,
        r: Request<pb::GetCityRequest>,
    ) -> Result<Response<pb::GetCityResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.get_city(&user, r.into_inner()).await?,
        ))
    }

    async fn move_building(
        &self,
        r: Request<pb::MoveBuildingRequest>,
    ) -> Result<Response<pb::Building>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.move_building(&user, r.into_inner()).await?,
        ))
    }

    async fn clear_ruin(
        &self,
        r: Request<pb::ClearRuinRequest>,
    ) -> Result<Response<pb::ClearRuinResponse>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.clear_ruin(&user, &r.into_inner().id).await?,
        ))
    }

    async fn get_prefs(
        &self,
        r: Request<pb::GetPrefsRequest>,
    ) -> Result<Response<pb::FocusPrefs>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(self.biz.get_prefs(&user).await?))
    }

    async fn update_prefs(
        &self,
        r: Request<pb::UpdatePrefsRequest>,
    ) -> Result<Response<pb::FocusPrefs>, Status> {
        let user = user_id_from_metadata(r.metadata())?;
        Ok(Response::new(
            self.biz.update_prefs(&user, r.into_inner()).await?,
        ))
    }
}
