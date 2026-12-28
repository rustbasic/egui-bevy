use bevy::{
    app::{SceneSpawnerSystems, SpawnScene},
    asset::{AssetId, AssetLoadError, AssetPath, LoadState, RecursiveDependencyLoadState},
    ecs::{
        component::ComponentCloneBehavior,
        reflect::{AppTypeRegistry, ReflectComponent},
        resource::IS_RESOURCE,
        schedule::common_conditions::resource_exists,
    },
    prelude::*,
    world_serialization::{WorldAsset, WorldAssetRoot, WorldInstanceSpawnError},
};
use std::{collections::HashSet, error::Error, fmt, sync::Arc};

/// Requests a [`WorldAssetRoot`] after the asset loads and its components pass registration checks.
///
/// Add this component in place of `WorldAssetRoot` with [`crate::EguiBevyPlugin`] installed.
/// Bevy's world serialization plugin handles approved requests and its normal ready events.
/// On failure the request is removed and the entity receives [`WorldAssetSpawnFailed`].
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct CheckedWorldAssetRoot(pub Handle<WorldAsset>);

/// A checked world asset request failed before entering Bevy's spawn queue.
#[derive(EntityEvent, Debug)]
pub struct WorldAssetSpawnFailed {
    /// The entity that requested the scene.
    pub entity: Entity,
    /// The world asset requested for this entity.
    pub asset_id: AssetId<WorldAsset>,
    /// The asset's path if it was loaded from an asset source.
    pub path: Option<AssetPath<'static>>,
    /// Why the request was rejected.
    pub error: WorldAssetSpawnFailure,
}

/// An error detected before submitting a checked world asset to Bevy.
#[derive(Debug)]
pub enum WorldAssetSpawnFailure {
    /// The asset or one of its dependencies could not load.
    Load(Arc<AssetLoadError>),
    /// A component is missing type registration or `ReflectComponent` data.
    ComponentRegistration(WorldInstanceSpawnError),
}

impl fmt::Display for WorldAssetSpawnFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(error) => error.fmt(formatter),
            Self::ComponentRegistration(error) => error.fmt(formatter),
        }
    }
}

impl Error for WorldAssetSpawnFailure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Load(error) => Some(error.as_ref()),
            Self::ComponentRegistration(error) => Some(error),
        }
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        SpawnScene,
        check_world_asset_roots
            .before(SceneSpawnerSystems::WorldInstanceSpawn)
            .run_if(resource_exists::<Assets<WorldAsset>>),
    );
}

fn check_world_asset_roots(
    mut commands: Commands,
    requests: Query<(Entity, &CheckedWorldAssetRoot)>,
    asset_server: Res<AssetServer>,
    world_assets: Res<Assets<WorldAsset>>,
    registry: Res<AppTypeRegistry>,
) {
    for (entity, CheckedWorldAssetRoot(handle)) in &requests {
        let asset_id = handle.id();
        let result = match asset_server.get_load_states(asset_id) {
            Some((LoadState::Failed(error), ..))
            | Some((_, _, RecursiveDependencyLoadState::Failed(error))) => {
                Err(WorldAssetSpawnFailure::Load(error))
            }
            None | Some((LoadState::Loaded, _, RecursiveDependencyLoadState::Loaded)) => {
                let Some(asset) = world_assets.get(asset_id) else {
                    continue;
                };
                validate_components(asset, &registry)
                    .map_err(WorldAssetSpawnFailure::ComponentRegistration)
            }
            Some(_) => continue,
        };

        commands.entity(entity).remove::<CheckedWorldAssetRoot>();
        match result {
            Ok(()) => {
                commands
                    .entity(entity)
                    .insert(WorldAssetRoot(handle.clone()));
            }
            Err(error) => commands.trigger(WorldAssetSpawnFailed {
                entity,
                asset_id,
                path: handle.path().cloned(),
                error,
            }),
        }
    }
}

fn validate_components(
    asset: &WorldAsset,
    registry: &AppTypeRegistry,
) -> Result<(), WorldInstanceSpawnError> {
    let registry = registry.read();
    let mut checked = HashSet::new();
    // Check the same component registration data as WorldAsset::write_to_world_with.
    for archetype in asset.world.archetypes().iter() {
        if archetype.is_empty() || archetype.contains(IS_RESOURCE) {
            continue;
        }
        for component_id in archetype.iter_components() {
            if !checked.insert(component_id) {
                continue;
            }
            let component = asset.world.components().get_info(component_id).expect(
                "a component in the asset's archetype has metadata in the asset's component registry",
            );
            if matches!(component.clone_behavior(), ComponentCloneBehavior::Ignore) {
                continue;
            }
            let registration = component
                .type_id()
                .and_then(|type_id| registry.get(type_id))
                .ok_or_else(|| WorldInstanceSpawnError::UnregisteredType {
                    std_type_name: component.name(),
                })?;
            if registration.data::<ReflectComponent>().is_none() {
                return Err(WorldInstanceSpawnError::UnregisteredComponent {
                    type_path: registration.type_info().type_path().to_string(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use bevy::{
        app::TaskPoolPlugin,
        world_serialization::{WorldInstanceReady, WorldSerializationPlugin},
    };
    use std::{
        io,
        time::{Duration, Instant},
    };

    #[derive(Component, Reflect)]
    #[reflect(Component)]
    struct Registered(u8);

    #[derive(Component)]
    struct Unregistered;

    #[derive(Component)]
    #[component(clone_behavior = Ignore)]
    struct Ignored;

    #[derive(Component, Reflect)]
    struct MissingReflectComponent;

    #[derive(Debug, PartialEq)]
    enum FailureKind {
        Load,
        UnregisteredType,
        MissingReflectComponent,
    }

    #[derive(Resource, Default)]
    struct SpawnEvents {
        failed: Vec<(Entity, AssetId<WorldAsset>, FailureKind)>,
        ready: Vec<Entity>,
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin::default(),
            WorldSerializationPlugin,
        ))
        .init_resource::<SpawnEvents>()
        .add_observer(
            |failed: On<WorldAssetSpawnFailed>, mut events: ResMut<SpawnEvents>| {
                let kind = match failed.error {
                    WorldAssetSpawnFailure::Load(_) => FailureKind::Load,
                    WorldAssetSpawnFailure::ComponentRegistration(
                        WorldInstanceSpawnError::UnregisteredType { .. },
                    ) => FailureKind::UnregisteredType,
                    WorldAssetSpawnFailure::ComponentRegistration(
                        WorldInstanceSpawnError::UnregisteredComponent { .. },
                    ) => FailureKind::MissingReflectComponent,
                    _ => panic!("unexpected world asset error: {}", failed.error),
                };
                events.failed.push((failed.entity, failed.asset_id, kind));
            },
        )
        .add_observer(
            |ready: On<WorldInstanceReady>, mut events: ResMut<SpawnEvents>| {
                events.ready.push(ready.entity);
            },
        );
        install(&mut app);
        app
    }

    fn request(app: &mut App, bundle: impl Bundle) -> (Entity, AssetId<WorldAsset>) {
        let mut scene = World::new();
        scene.spawn(bundle);
        let world = app.world_mut();
        let handle = world
            .resource_mut::<Assets<WorldAsset>>()
            .add(WorldAsset::new(scene));
        let asset_id = handle.id();
        (world.spawn(CheckedWorldAssetRoot(handle)).id(), asset_id)
    }

    #[test]
    fn missing_registrations_leave_the_root_intact_and_other_worlds_spawn() {
        let mut app = test_app();
        app.register_type::<Registered>()
            .register_type::<MissingReflectComponent>();
        let (invalid, invalid_asset) = request(&mut app, (Registered(99), Unregistered));
        let (missing_metadata, missing_metadata_asset) = request(&mut app, MissingReflectComponent);
        let (valid, _) = request(&mut app, (Registered(42), Ignored));
        app.update();
        app.update();

        let world = app.world_mut();
        let events = world.resource::<SpawnEvents>();
        assert_eq!(events.failed.len(), 2);
        assert!(
            events
                .failed
                .contains(&(invalid, invalid_asset, FailureKind::UnregisteredType))
        );
        assert!(events.failed.contains(&(
            missing_metadata,
            missing_metadata_asset,
            FailureKind::MissingReflectComponent
        )));
        assert_eq!(events.ready, [valid]);
        for root in [invalid, missing_metadata] {
            assert!(world.get::<Transform>(root).is_some());
            assert!(world.get::<Children>(root).is_none());
            assert!(world.get::<CheckedWorldAssetRoot>(root).is_none());
            assert!(world.get::<WorldAssetRoot>(root).is_none());
        }
        let mut registered = world.query::<&Registered>();
        assert_eq!(
            registered
                .iter(world)
                .map(|component| component.0)
                .collect::<Vec<_>>(),
            [42]
        );
    }

    #[test]
    fn a_loading_request_waits_and_a_load_failure_is_delivered_once() {
        let mut app = test_app();
        let handle = app
            .world()
            .resource::<Assets<WorldAsset>>()
            .reserve_handle();
        let root = app
            .world_mut()
            .spawn(CheckedWorldAssetRoot(handle.clone()))
            .id();
        app.update();
        assert!(app.world().get::<CheckedWorldAssetRoot>(root).is_some());
        assert!(app.world().resource::<SpawnEvents>().failed.is_empty());

        let handle = app.world().resource::<AssetServer>().add_async(async {
            Err::<WorldAsset, _>(io::Error::other("test world asset load failed"))
        });
        let asset_id = handle.id();
        app.world_mut()
            .entity_mut(root)
            .insert(CheckedWorldAssetRoot(handle));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.update();
            if app.world().get::<CheckedWorldAssetRoot>(root).is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the asset load error was not delivered"
            );
            std::thread::yield_now();
        }
        app.update();
        assert_eq!(
            app.world().resource::<SpawnEvents>().failed,
            [(root, asset_id, FailureKind::Load)]
        );
        assert!(app.world().get::<WorldAssetRoot>(root).is_none());
    }
}
