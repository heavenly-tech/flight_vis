//! Distress alert JSON for club-scoped map feeds (kiosk, admin, member — never public).

use super::db_distress_pg::DistressAlertRow;
use super::emergency_numbers::{
    distress_backup_disclaimer_es, emergency_numbers_to_json, EmergencyNumber,
};
use super::map::TailLivePosition;
use super::ClubDb;
use serde_json::json;

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DistressMapAlert {
    pub alert_id: String,
    pub alert_uuid: String,
    pub status: String,
    pub aircraft_registration: Option<String>,
    pub flight_id: Option<String>,
    pub last_t_ms: i64,
    pub last_lat: f64,
    pub last_lon: f64,
    pub backup_disclaimer: String,
    pub emergency_numbers: serde_json::Value,
}

pub async fn distress_map_alerts_for_club(db: &ClubDb, club_id: &str) -> Vec<DistressMapAlert> {
    let numbers = db.club_emergency_numbers(club_id).await;
    let disclaimer = distress_backup_disclaimer_es(&numbers);
    let nums_json = emergency_numbers_to_json(&numbers);
    db.active_distress_for_club(club_id)
        .await
        .into_iter()
        .map(|row| row_to_map_alert(row, &disclaimer, &nums_json))
        .collect()
}

fn row_to_map_alert(
    row: DistressAlertRow,
    disclaimer: &str,
    numbers: &serde_json::Value,
) -> DistressMapAlert {
    DistressMapAlert {
        alert_id: row.id,
        alert_uuid: row.alert_uuid,
        status: row.status,
        aircraft_registration: row.aircraft_registration,
        flight_id: row.flight_id,
        last_t_ms: row.last_t_ms,
        last_lat: row.last_lat,
        last_lon: row.last_lon,
        backup_disclaimer: disclaimer.to_string(),
        emergency_numbers: numbers.clone(),
    }
}

pub fn attach_distress_to_aircraft(
    aircraft: &mut [TailLivePosition],
    alerts: &[DistressMapAlert],
) {
    for ac in aircraft.iter_mut() {
        if let Some(alert) = alerts.iter().find(|a| {
            a.status == "active"
                && ((a.flight_id.as_deref() == Some(ac.flight_id.as_str()))
                    || a.aircraft_registration.as_deref() == Some(ac.tail.as_str()))
        }) {
            ac.distress_alert_id = Some(alert.alert_id.clone());
        }
    }
}

pub fn distress_alerts_json(alerts: &[DistressMapAlert]) -> serde_json::Value {
    json!(alerts)
}