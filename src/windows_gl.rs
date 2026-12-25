use bevy::{
    core_pipeline::{Core2d, Core3d},
    ecs::{
        error::{BevyError, ErrorContext},
        schedule::{
            FixedBitSet, ScheduleLabel, Schedules, SingleThreadedExecutor, SystemExecutor,
            SystemSchedule, default_executor,
        },
    },
    prelude::*,
    render::{
        Render,
        renderer::{RenderAdapterInfo, RenderGraph},
    },
};

pub(super) fn configure_render_executors(
    adapter: Res<RenderAdapterInfo>,
    mut schedules: ResMut<Schedules>,
    mut installed: Local<bool>,
) {
    if *installed || adapter.backend != wgpu::Backend::Gl {
        return;
    }
    if schedules.get(Render).is_none() {
        return;
    }

    // The render graph and camera schedules each run with their own executor.
    for label in [
        Render.intern(),
        RenderGraph.intern(),
        Core2d.intern(),
        Core3d.intern(),
    ] {
        if let Some(schedule) = schedules.get_mut(label) {
            schedule.set_executor(GlRenderExecutor {
                gl: SingleThreadedExecutor::new(),
                default: default_executor(),
            });
        }
    }
    *installed = true;
    bevy::log::info!("egui-bevy: running Windows GL render and camera schedules on one thread");
}

struct GlRenderExecutor {
    gl: SingleThreadedExecutor,
    default: Box<dyn SystemExecutor>,
}

impl SystemExecutor for GlRenderExecutor {
    fn init(&mut self, schedule: &SystemSchedule) {
        self.gl.init(schedule);
        self.default.init(schedule);
    }

    fn run(
        &mut self,
        schedule: &mut SystemSchedule,
        world: &mut World,
        skip_systems: Option<&FixedBitSet>,
        error_handler: fn(BevyError, ErrorContext),
    ) {
        // A recovered device can use a different backend in the same render world.
        let executor: &mut dyn SystemExecutor = if world
            .get_resource::<RenderAdapterInfo>()
            .is_some_and(|adapter| adapter.backend == wgpu::Backend::Gl)
        {
            &mut self.gl
        } else {
            self.default.as_mut()
        };
        executor.run(schedule, world, skip_systems, error_handler);
    }

    fn set_apply_final_deferred(&mut self, value: bool) {
        self.gl.set_apply_final_deferred(value);
        self.default.set_apply_final_deferred(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::RenderStartup;

    #[derive(Resource, Default)]
    struct RenderRuns {
        systems: usize,
        fallback: usize,
    }

    struct RecordingExecutor;

    impl SystemExecutor for RecordingExecutor {
        fn init(&mut self, _: &SystemSchedule) {}

        fn run(
            &mut self,
            _: &mut SystemSchedule,
            world: &mut World,
            _: Option<&FixedBitSet>,
            _: fn(BevyError, ErrorContext),
        ) {
            world.resource_mut::<RenderRuns>().fallback += 1;
        }

        fn set_apply_final_deferred(&mut self, _: bool) {}
    }

    fn set_backend(app: &mut App, backend: wgpu::Backend) {
        app.insert_resource(RenderAdapterInfo::new(wgpu::AdapterInfo::new(
            wgpu::DeviceType::Other,
            backend,
        )));
    }

    #[test]
    fn only_gl_startup_installs_serial_render_and_camera_executors() {
        let mut app = App::new();
        let labels = [
            Render.intern(),
            RenderGraph.intern(),
            Core2d.intern(),
            Core3d.intern(),
        ];
        app.init_resource::<RenderRuns>()
            .add_systems(RenderStartup, configure_render_executors);
        for label in labels {
            app.add_systems(label, |mut runs: ResMut<RenderRuns>| runs.systems += 1);
            app.get_schedule_mut(label)
                .unwrap()
                .set_executor(RecordingExecutor);
        }

        set_backend(&mut app, wgpu::Backend::Dx12);
        app.world_mut().run_schedule(RenderStartup);
        for label in labels {
            app.world_mut().run_schedule(label);
        }
        assert_eq!(app.world().resource::<RenderRuns>().fallback, labels.len());
        assert_eq!(app.world().resource::<RenderRuns>().systems, 0);

        set_backend(&mut app, wgpu::Backend::Gl);
        app.world_mut().run_schedule(RenderStartup);
        for label in labels {
            app.world_mut().run_schedule(label);
        }
        assert_eq!(app.world().resource::<RenderRuns>().fallback, labels.len());
        assert_eq!(app.world().resource::<RenderRuns>().systems, labels.len());
    }

    #[test]
    fn recovering_to_another_backend_uses_the_fallback_executor() {
        let mut app = App::new();
        app.init_resource::<RenderRuns>()
            .add_systems(Render, |mut runs: ResMut<RenderRuns>| runs.systems += 1);
        app.get_schedule_mut(Render)
            .unwrap()
            .set_executor(GlRenderExecutor {
                gl: SingleThreadedExecutor::new(),
                default: Box::new(RecordingExecutor),
            });

        set_backend(&mut app, wgpu::Backend::Gl);
        app.world_mut().run_schedule(Render);
        assert_eq!(app.world().resource::<RenderRuns>().fallback, 0);
        assert_eq!(app.world().resource::<RenderRuns>().systems, 1);

        set_backend(&mut app, wgpu::Backend::Vulkan);
        app.world_mut().run_schedule(Render);
        assert_eq!(app.world().resource::<RenderRuns>().fallback, 1);
        assert_eq!(app.world().resource::<RenderRuns>().systems, 1);
    }
}
