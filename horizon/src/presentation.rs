use crate::{
    Mod,
    model::{Flag, Volume},
    store::Particle,
};
use mod_api::{ParticleOptions, PlayerRef, ServerHost, Text, text::TextStyle};

pub fn occupation(host: &mut dyn ServerHost, player: PlayerRef, owner: &str) {
    let title = colored("私人领地", "gold");
    let subtitle = colored("已被 ", "gray")
        .append(colored(owner, "white"))
        .append(colored(" 占领.", "gray"));
    if title.validate_depth().is_ok()
        && subtitle.validate_depth().is_ok()
        && player.title_times(host, 10, 40, 10)
        && matches!(player.subtitle(host, subtitle), Ok(true))
    {
        let _ = player.title(host, title);
    }
}

pub fn colored(value: &str, color: &str) -> Text {
    let mut style = TextStyle::default();
    style.color = Some(color.into());
    Text::literal(value).with_style(style)
}

pub fn draw_expansion_preview(
    modification: &Mod,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    volume: &Volume,
) -> bool {
    let Some((particle, viewer)) = modification
        .survey_particle
        .get()
        .zip(player.entity().position(host))
    else {
        return false;
    };
    let points = {
        let service = modification.service();
        let Ok(config) = service.ready() else {
            return false;
        };
        let settings = &config.settings.particle;
        let preview = Particle {
            period: settings.period,
            distance: settings.distance,
            range: settings.range,
            budget: settings.budget.min(256),
        };
        boundary_points(std::iter::once(volume), viewer, &preview)
    };
    let options = ParticleOptions::simple(*particle);
    let mut shown = false;
    for point in points {
        shown |= player.particle(host, &options, None, point);
    }
    shown
}

pub fn draw_boundaries(modification: &Mod, host: &mut dyn ServerHost) {
    if !modification.service().boundary_draw_due() {
        return;
    }
    let Some(particle) = modification.boundary_particle.get() else {
        return;
    };

    let options = ParticleOptions::simple(*particle);
    for player in host.players().server_players() {
        let Some((dimension, viewer)) = player.dimension(host).zip(player.entity().position(host))
        else {
            continue;
        };
        let dimension = dimension.to_string();
        let points = {
            let service = modification.service();
            let Ok(config) = service.ready() else { return };
            let world = service.world(&dimension);
            let volumes = service
                .index
                .areas
                .values()
                .filter(|area| {
                    area.world == world
                        && area.enabled(Flag::Particle, Flag::Particle.default_value())
                })
                .flat_map(|area| &area.volumes);
            scheduled_boundary_points(volumes, viewer, &config.settings.particle)
        };
        for at in points {
            let _ = player.particle(host, &options, None, at);
        }
    }
}

/// Paper's periodic task first checks the distance to the core, including Y.
/// A ruler preview is requested explicitly and uses only the visible edges.
pub fn scheduled_boundary_points<'a>(
    volumes: impl Iterator<Item = &'a Volume>,
    viewer: [f64; 3],
    config: &Particle,
) -> Vec<[f64; 3]> {
    let range = config.effective().range;
    let nearby = volumes.filter(|volume| {
        let radius = [0, 2].map(|axis| {
            let center = volume.core_pos[axis];
            center.abs_diff(volume.min[axis]).max(center.abs_diff(volume.max[axis]))
        });
        let limit = range + f64::from(radius[0].max(radius[1]));
        let distance_sq = volume.core_pos.into_iter().zip(viewer)
            .map(|(center, pos)| (f64::from(center) - pos).powi(2))
            .sum::<f64>();
        distance_sq <= limit.powi(2)
    });
    boundary_points(nearby, viewer, config)
}

pub fn boundary_points<'a>(
    volumes: impl Iterator<Item = &'a Volume>,
    viewer: [f64; 3],
    config: &Particle,
) -> Vec<[f64; 3]> {
    let Particle { range, distance, budget, .. } = config.effective();
    let budget = budget as usize;
    let within = |pos: [f64; 3], radius: f64| {
        pos.into_iter()
            .zip(viewer)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            <= radius.powi(2)
    };
    let mut points = Vec::new();
    if !range.is_finite() || !distance.is_finite() || budget == 0 {
        return points;
    }
    for volume in volumes {
        let min = volume.min.map(f64::from);
        let max = volume.max.map(|value| f64::from(value) + 1.0);
        let nearest = std::array::from_fn(|axis| viewer[axis].clamp(min[axis], max[axis]));
        if !within(nearest, range) {
            continue;
        }
        for axis in 0..3 {
            let first = ((viewer[axis] - range - min[axis]) / distance).ceil().max(0.0);
            let end = max[axis].min(viewer[axis] + range);
            for fixed_1 in [min[(axis + 1) % 3], max[(axis + 1) % 3]] {
                for fixed_2 in [min[(axis + 2) % 3], max[(axis + 2) % 3]] {
                    let mut pos = min;
                    pos[axis] += first * distance;
                    pos[(axis + 1) % 3] = fixed_1;
                    pos[(axis + 2) % 3] = fixed_2;
                    while pos[axis] <= end {
                        if within(pos, range) {
                            points.push(pos);
                            if points.len() == budget {
                                return points;
                            }
                        }
                        pos[axis] += distance;
                    }
                }
            }
        }
    }
    points
}
