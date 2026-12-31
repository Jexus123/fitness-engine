use serde::Deserialize;
use xh_model::model::{Equipment, Exercise, MediaRef, Muscle};
use xh_model::HealthError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenGymRaw {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "variantOf")]
    variant_of: Option<String>,
    #[serde(default)]
    body_part: String,
    #[serde(default)]
    equipment: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    secondary_muscles: Vec<String>,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    instructions: Vec<String>,
    #[serde(default, rename = "gifUrl")]
    gif_url: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    image_url: Option<String>,
}

/// Parse one exercise in openGym's catalogue JSON shape
/// (catalogue/exercises/NNNN.json: id, name, bodyPart, equipment, target,
/// secondaryMuscles, category, description, instructions).
/// This lets the user's existing openGym clone catalogue be imported
/// into this engine without bundling or copying its data files.
pub fn import_opengym_json(text: &str) -> Result<Exercise, HealthError> {
    let raw: OpenGymRaw = serde_json::from_str(text).map_err(|e| HealthError::Parse {
        format: "opengym_json",
        at: e.column() as u64,
        msg: e.to_string(),
    })?;
    if raw.name.trim().is_empty() {
        return Err(HealthError::Invalid {
            field: "name",
            reason: match &raw.variant_of {
                Some(base) => format!(
                    "variant stub {} -> {} (import its base exercise instead)",
                    raw.id, base
                ),
                None => format!("missing field `name` for exercise {}", raw.id),
            },
        });
    }
    let mut primary = Muscle::from_loose(&raw.target);
    if primary == Muscle::Other {
        primary = Muscle::from_loose(&raw.body_part);
    }
    let mut instructions = raw.instructions.clone();
    if instructions.is_empty() && !raw.description.trim().is_empty() {
        instructions.push(raw.description.trim().to_string());
    }
    // Media by reference: explicit gif/image fields win; otherwise the
    // standard openGym checkout layout (catalogue/media/still|clip/<id>.*)
    // is referenced so a hosted openGym clone can serve the animations.
    let mut media: Vec<MediaRef> = Vec::new();
    if let Some(g) = &raw.gif_url {
        if !g.trim().is_empty() {
            media.push(MediaRef::new("animation", g.trim()));
        }
    }
    for u in [&raw.image, &raw.image_url].into_iter().flatten() {
        if !u.trim().is_empty() {
            let r = MediaRef::new("image", u.trim());
            if !media.contains(&r) {
                media.push(r);
            }
        }
    }
    if media.is_empty() {
        media = opengym_media_refs(&raw.id);
    }
    let media_ref = media.first().map(|m| m.url.clone());
    Ok(Exercise {
        id: raw.id,
        name: raw.name,
        primary,
        secondary: raw
            .secondary_muscles
            .iter()
            .map(|s| Muscle::from_loose(s))
            .filter(|m| *m != Muscle::Other)
            .collect(),
        equipment: Equipment::from_loose(&raw.equipment),
        body_part: raw.body_part,
        category: raw.category,
        instructions,
        custom: false,
        media_ref,
        media,
    })
}

/// Media references for an exercise id in an openGym checkout layout:
/// catalogue/media/still/<id>.webp and catalogue/media/clip/<id>.mp4.
/// References only — serve the checkout (or a copy of its media tree)
/// under `FITNESS_MEDIA_BASE_URL` to make them playable.
pub fn opengym_media_refs(exercise_id: &str) -> Vec<MediaRef> {
    vec![
        MediaRef::new("still", format!("catalogue/media/still/{exercise_id}.webp")),
        MediaRef::new("clip", format!("catalogue/media/clip/{exercise_id}.mp4")),
    ]
}

/// All distinct media urls for an exercise (media list plus legacy `media_ref`).
pub fn exercise_media_urls(ex: &Exercise) -> Vec<String> {
    let mut out: Vec<String> = ex.media.iter().map(|m| m.url.clone()).collect();
    if let Some(r) = &ex.media_ref {
        if !out.contains(r) {
            out.push(r.clone());
        }
    }
    out
}

fn join_media_url(base: &str, url: &str) -> String {
    if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("data:")
        || base.is_empty()
    {
        return url.to_string();
    }
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        url.trim_start_matches('/')
    )
}

/// Rewrite relative media urls of one exercise onto a base url (e.g. the
/// served openGym checkout). Returns how many urls were rewritten.
pub fn apply_media_base_to_exercise(ex: &mut Exercise, base: &str) -> usize {
    if base.trim().is_empty() {
        return 0;
    }
    let mut n = 0usize;
    for m in &mut ex.media {
        let joined = join_media_url(base, &m.url);
        if joined != m.url {
            m.url = joined;
            n += 1;
        }
    }
    if let Some(r) = &ex.media_ref {
        let joined = join_media_url(base, r);
        if joined != *r {
            ex.media_ref = Some(joined);
            n += 1;
        }
    }
    n
}

/// Rewrite relative media urls for a whole catalogue onto a base url.
pub fn apply_media_base(catalog: &mut [Exercise], base: &str) -> usize {
    catalog
        .iter_mut()
        .map(|e| apply_media_base_to_exercise(e, base))
        .sum()
}

pub fn import_opengym_many(texts: &[String]) -> (Vec<Exercise>, Vec<String>) {
    let mut ok = Vec::new();
    let mut errors = Vec::new();
    for t in texts {
        match import_opengym_json(t) {
            Ok(e) => ok.push(e),
            Err(e) => errors.push(e.to_string()),
        }
    }
    (ok, errors)
}

pub fn search_catalog<'a>(
    catalog: &'a [Exercise],
    query: &str,
    primary: Option<Muscle>,
    equipment: Option<&Equipment>,
) -> Vec<&'a Exercise> {
    let q = query.trim().to_lowercase();
    catalog
        .iter()
        .filter(|e| {
            if let Some(m) = primary {
                if e.primary != m {
                    return false;
                }
            }
            if let Some(eq) = equipment {
                if &e.equipment != eq {
                    return false;
                }
            }
            if q.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {}",
                e.name.to_lowercase(),
                e.id.to_lowercase(),
                e.category.to_lowercase(),
                e.body_part.to_lowercase()
            );
            q.split_whitespace().all(|w| hay.contains(w))
        })
        .collect()
}

fn ex(
    id: &str,
    name: &str,
    primary: Muscle,
    secondary: Vec<Muscle>,
    equipment: Equipment,
    body_part: &str,
    instruction: &str,
) -> Exercise {
    Exercise {
        id: id.to_string(),
        name: name.to_string(),
        primary,
        secondary,
        equipment,
        body_part: body_part.to_string(),
        category: "strength".to_string(),
        instructions: vec![instruction.to_string()],
        custom: false,
        media_ref: None,
        media: Vec::new(),
    }
}

/// Small built-in seed catalogue (original short instructions) so the app
/// works out of the box. The full 5,600+ exercise openGym catalogue can be
/// imported locally with `import_opengym_json` / the server import endpoint.
pub fn seed_catalog() -> Vec<Exercise> {
    use Equipment::{Band, Barbell, BodyWeight, Cable, Dumbbell, Kettlebell, Machine};
    use Muscle::{
        Abs, Back, Biceps, Calves, Cardio, Chest, Forearms, FullBody, Glutes, Hamstrings, Obliques,
        Quads, Shoulders, Triceps,
    };
    vec![
        ex(
            "bench-press",
            "Bench Press",
            Chest,
            vec![Triceps, Shoulders],
            Barbell,
            "chest",
            "Lower the bar to mid-chest under control, then press up and slightly back.",
        ),
        ex(
            "incline-db-press",
            "Incline Dumbbell Press",
            Chest,
            vec![Shoulders, Triceps],
            Dumbbell,
            "chest",
            "Press the dumbbells up from shoulder height on a 30-45 degree incline.",
        ),
        ex(
            "push-up",
            "Push-Up",
            Chest,
            vec![Triceps, Abs],
            BodyWeight,
            "chest",
            "Keep a straight line from head to heels and lower until your chest nears the floor.",
        ),
        ex(
            "overhead-press",
            "Overhead Press",
            Shoulders,
            vec![Triceps],
            Barbell,
            "shoulders",
            "Press the bar overhead, squeezing your glutes and bracing your core.",
        ),
        ex(
            "lateral-raise",
            "Lateral Raise",
            Shoulders,
            vec![],
            Dumbbell,
            "shoulders",
            "Raise the dumbbells out to the sides with a slight bend in the elbows.",
        ),
        ex(
            "pull-up",
            "Pull-Up",
            Back,
            vec![Biceps, Forearms],
            BodyWeight,
            "back",
            "Pull your chin over the bar, then lower yourself slowly.",
        ),
        ex(
            "barbell-row",
            "Barbell Row",
            Back,
            vec![Biceps, Hamstrings],
            Barbell,
            "back",
            "Hinge to about 45 degrees and row the bar into your lower ribs.",
        ),
        ex(
            "lat-pulldown",
            "Lat Pulldown",
            Back,
            vec![Biceps],
            Machine,
            "back",
            "Drive your elbows down and back as you pull the bar to your upper chest.",
        ),
        ex(
            "deadlift",
            "Deadlift",
            Hamstrings,
            vec![Glutes, Back],
            Barbell,
            "upper legs",
            "Push the floor away, keeping the bar close to your shins and thighs.",
        ),
        ex(
            "squat",
            "Barbell Squat",
            Quads,
            vec![Glutes, Hamstrings],
            Barbell,
            "upper legs",
            "Sit down between your heels and drive up through your whole foot.",
        ),
        ex(
            "leg-press",
            "Leg Press",
            Quads,
            vec![Glutes],
            Machine,
            "upper legs",
            "Lower the sled until your knees reach about 90 degrees, then press.",
        ),
        ex(
            "romanian-deadlift",
            "Romanian Deadlift",
            Hamstrings,
            vec![Glutes],
            Barbell,
            "upper legs",
            "Hinge at the hips, sliding the bar down your thighs with soft knees.",
        ),
        ex(
            "hip-thrust",
            "Hip Thrust",
            Glutes,
            vec![Hamstrings],
            Barbell,
            "upper legs",
            "Drive your hips up until your torso and thighs form a straight line.",
        ),
        ex(
            "calf-raise",
            "Calf Raise",
            Calves,
            vec![],
            Machine,
            "lower legs",
            "Press through the balls of your feet and pause at the top.",
        ),
        ex(
            "dumbbell-curl",
            "Dumbbell Curl",
            Biceps,
            vec![Forearms],
            Dumbbell,
            "upper arms",
            "Curl without swinging, keeping your elbows pinned at your sides.",
        ),
        ex(
            "hammer-curl",
            "Hammer Curl",
            Biceps,
            vec![Forearms],
            Dumbbell,
            "upper arms",
            "Curl with a neutral grip, palms facing each other.",
        ),
        ex(
            "triceps-pushdown",
            "Triceps Pushdown",
            Triceps,
            vec![],
            Cable,
            "upper arms",
            "Lock your elbows at your sides and press the rope down and apart.",
        ),
        ex(
            "bench-dip",
            "Bench Dip",
            Triceps,
            vec![Chest, Shoulders],
            BodyWeight,
            "upper arms",
            "Lower with your elbows tracking back, then press through your palms.",
        ),
        ex(
            "plank",
            "Plank",
            Abs,
            vec![Shoulders],
            BodyWeight,
            "waist",
            "Hold a straight line from head to heels, breathing steadily.",
        ),
        ex(
            "cable-crunch",
            "Cable Crunch",
            Abs,
            vec![Obliques],
            Cable,
            "waist",
            "Curl your ribs toward your pelvis, exhaling as you crunch.",
        ),
        ex(
            "farmer-carry",
            "Farmer Carry",
            Forearms,
            vec![Shoulders, FullBody],
            Kettlebell,
            "shoulders",
            "Carry heavy weights at your sides with tall posture and short steps.",
        ),
        ex(
            "goblet-squat",
            "Goblet Squat",
            Quads,
            vec![Glutes, Abs],
            Kettlebell,
            "upper legs",
            "Hold the kettlebell at your chest and squat between your heels.",
        ),
        ex(
            "band-row",
            "Band Row",
            Back,
            vec![Biceps],
            Band,
            "back",
            "Row the band into your ribs, squeezing your shoulder blades together.",
        ),
        ex(
            "run",
            "Run",
            Cardio,
            vec![Quads, Calves],
            BodyWeight,
            "cardio",
            "Run at a pace where you can still speak in short sentences.",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_catalog_searches_by_muscle_and_equipment() {
        let cat = seed_catalog();
        let chest = search_catalog(&cat, "", Some(Muscle::Chest), None);
        assert!(chest.len() >= 3);
        let bw = search_catalog(&cat, "push", None, Some(&Equipment::BodyWeight));
        assert_eq!(bw.len(), 1);
        assert_eq!(bw[0].name, "Push-Up");
    }

    #[test]
    fn imports_opengym_shape() {
        let json = r#"{"id":"0001","name":"3/4 sit-up","bodyPart":"waist","equipment":"body weight","target":"abs","secondaryMuscles":["hip flexors","lower back"],"category":"calisthenics","description":"A shortened sit-up.","instructions":["Lie flat on your back."]}"#;
        let e = import_opengym_json(json).expect("import");
        assert_eq!(e.id, "0001");
        assert_eq!(e.primary, Muscle::Abs);
        assert_eq!(e.equipment, Equipment::BodyWeight);
        assert!(e.secondary.contains(&Muscle::Back));
        // Variant stubs ({"id":"0004","variantOf":"5266"}) are skipped cleanly.
        let stub = r#"{"id":"0004","variantOf":"5266"}"#;
        let err = import_opengym_json(stub).expect_err("stub must be skipped");
        assert!(
            err.to_string().contains("variant stub"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn media_refs_by_reference_and_base_join() {
        // No explicit media fields: standard openGym checkout layout by reference.
        let json = r#"{"id":"0001","name":"3/4 sit-up","bodyPart":"waist","equipment":"body weight","target":"abs","instructions":["Lie flat."]}"#;
        let e = import_opengym_json(json).expect("import");
        let urls = exercise_media_urls(&e);
        assert!(
            urls.contains(&"catalogue/media/still/0001.webp".to_string()),
            "{urls:?}"
        );
        assert!(
            urls.contains(&"catalogue/media/clip/0001.mp4".to_string()),
            "{urls:?}"
        );
        // Explicit gifUrl wins and is a single animation reference.
        let gif = r#"{"id":"x1","name":"Gif Ex","bodyPart":"chest","equipment":"body weight","target":"chest","gifUrl":"https://cdn.example/x.gif","instructions":[]}"#;
        let g = import_opengym_json(gif).expect("import gif");
        assert_eq!(g.media.len(), 1);
        assert_eq!(g.media[0].kind, "animation");
        assert_eq!(g.media_ref.as_deref(), Some("https://cdn.example/x.gif"));
        // Base join: relative rewritten, absolute untouched, empty base is a no-op.
        let mut cat = vec![e, g];
        assert_eq!(apply_media_base(&mut cat, ""), 0);
        let n = apply_media_base(&mut cat, "https://files.example/og/");
        assert_eq!(n, 3); // 2 media urls + media_ref on the first exercise; the absolute gif is untouched
        assert!(exercise_media_urls(&cat[0])
            .contains(&"https://files.example/og/catalogue/media/clip/0001.mp4".to_string()));
        assert!(exercise_media_urls(&cat[1]).contains(&"https://cdn.example/x.gif".to_string()));
    }
}
