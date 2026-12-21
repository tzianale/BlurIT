use serde::Serialize;

/// How bad a single finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Yellow,
    Red,
}

/// Overall colour of a file: the worst of its findings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Score {
    Green,
    Yellow,
    Red,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Location,
    Identity,
    Device,
    Time,
    Software,
    Hidden,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// Where it was found and its raw name, e.g. "EXIF GPSLatitude".
    pub field: String,
    /// What the user reads: "GPS position", "Camera serial number".
    pub label: String,
    pub value: String,
    pub category: Category,
    pub severity: Severity,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Gps {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub format: String,
    pub score: Score,
    pub findings: Vec<Finding>,
    /// `clean` can produce a copy without the findings.
    pub cleanable: bool,
    /// Anything the user should know: "not checked", "can't remove", ...
    pub notes: Vec<String>,
    pub gps: Option<Gps>,
}

impl Report {
    pub fn new(format: &str) -> Self {
        Report {
            format: format.to_string(),
            score: Score::Green,
            findings: Vec::new(),
            cleanable: false,
            notes: Vec::new(),
            gps: None,
        }
    }

    pub fn finish(mut self) -> Self {
        self.findings
            .dedup_by(|a, b| a.field == b.field && a.value == b.value);
        self.score = self
            .findings
            .iter()
            .map(|f| match f.severity {
                Severity::Red => Score::Red,
                Severity::Yellow => Score::Yellow,
            })
            .max()
            .unwrap_or(Score::Green);
        self
    }

    pub fn add(&mut self, f: Finding) {
        if self.findings.len() < MAX_FINDINGS {
            self.findings.push(f);
        }
    }
}

const MAX_FINDINGS: usize = 200;

/// Make a value safe and short for display.
pub fn display_value(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    let t = cleaned.trim();
    if t.chars().count() > 200 {
        let short: String = t.chars().take(200).collect();
        format!("{short}…")
    } else {
        t.to_string()
    }
}
