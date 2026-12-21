//! The one place that decides how bad a metadata field is.
//!
//! Red: location, names of people, device serials, hidden content.
//! Yellow: device and software models, dates, editing history, free-text comments.

use crate::report::{display_value, Category, Finding, Severity};

use Category::*;
use Severity::*;

/// Classify a field by its normalised name (EXIF tag name, XMP local name, PNG keyword,
/// PDF info key, Office property). Unknown names return `None` and are not reported.
pub fn classify(name: &str) -> Option<(&'static str, Category, Severity)> {
    let n = name.to_ascii_lowercase();
    let n = n.as_str();
    let r = match n {
        // Location
        "gpslatitude" | "gpslongitude" | "gpsposition" | "gpscoordinates" | "location" => {
            ("GPS position", Location, Red)
        }
        "gpsaltitude" => ("GPS altitude", Location, Red),
        "gpsdestlatitude" | "gpsdestlongitude" => ("GPS destination", Location, Red),
        "gpsareainformation" | "gpsprocessingmethod" => ("GPS details", Location, Red),
        "city" | "state" | "country" | "sublocation" | "countrycode" | "province" => {
            ("Place name", Location, Red)
        }
        // People
        "artist" | "author" | "creator" | "by-line" | "lastmodifiedby" | "authorsposition"
        | "captionwriter" | "ownername" | "cameraownername" | "copyright" | "rights"
        | "manager" | "company" | "xpauthor" | "contributor" | "publisher" => {
            ("Person or company name", Identity, Red)
        }
        // Device serials and unique IDs
        "serialnumber" | "bodyserialnumber" | "cameraserialnumber" | "internalserialnumber" => {
            ("Camera serial number", Device, Red)
        }
        "lensserialnumber" => ("Lens serial number", Device, Red),
        "imageuniqueid" | "documentid" | "originaldocumentid" | "instanceid" => {
            ("Unique image or document ID", Device, Red)
        }
        // Device and software models
        "make" => ("Camera maker", Device, Yellow),
        "model" | "uniquecameramodel" => ("Camera model", Device, Yellow),
        "lensmodel" | "lensmake" | "lens" => ("Lens", Device, Yellow),
        "software" | "creatortool" | "producer" | "application" | "appversion" | "hostcomputer" => {
            ("Software", Software, Yellow)
        }
        // Dates
        "datetime" | "datetimeoriginal" | "datetimedigitized" | "createdate" | "modifydate"
        | "metadatadate" | "creationdate" | "moddate" | "created" | "modified"
        | "creation time" | "gpsdatestamp" | "lastprinted" => ("Date and time", Time, Yellow),
        // History and free text
        "history" | "derivedfrom" | "revision" | "totaltime" | "editingduration" => {
            ("Editing history", Software, Yellow)
        }
        "comment" | "usercomment" | "description" | "imagedescription" | "subject" | "keywords"
        | "title" | "xpcomment" | "xpsubject" | "xpkeywords" | "xptitle" | "disclaimer"
        | "warning" | "source" | "category" | "contentstatus" | "label" => {
            ("Text note", Other, Yellow)
        }
        _ => return None,
    };
    Some(r)
}

/// Build a finding if `name` is a known field and `value` isn't empty.
pub fn finding(source: &str, name: &str, value: &str) -> Option<Finding> {
    let (label, category, severity) = classify(name)?;
    let value = display_value(value);
    if value.is_empty() {
        return None;
    }
    Some(Finding {
        field: display_value(&format!("{source} {name}")),
        label: label.to_string(),
        value,
        category,
        severity,
    })
}

/// A finding for content the user can't see in the file but the recipient can.
pub fn hidden(source: &str, label: &str, value: &str) -> Finding {
    Finding {
        field: display_value(&format!("{source} hidden")),
        label: label.to_string(),
        value: display_value(value),
        category: Hidden,
        severity: Red,
    }
}

/// A finding with an explicit severity, for things not keyed by a field name.
pub fn custom(
    source: &str,
    label: &str,
    value: &str,
    category: Category,
    severity: Severity,
) -> Finding {
    Finding {
        field: display_value(source),
        label: label.to_string(),
        value: display_value(value),
        category,
        severity,
    }
}
