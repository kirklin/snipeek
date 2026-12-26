//! Opening Snipeek when the user logs in.

use anyhow::{Result, anyhow};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn is_enabled() -> bool {
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Works only for the app in its bundle, not for a bare executable.
pub fn set_enabled(enabled: bool) -> Result<()> {
    let service = unsafe { SMAppService::mainAppService() };
    let result = unsafe {
        if enabled {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    result.map_err(|error| anyhow!("{}", error.localizedDescription()))
}
