//! Check disabled, missing standard library and wrong-digest cases in a scratch instance.
use horizon_mod_package::{dependencies, mod_list};
use horizon_mod_package::{manifest::Side, selection::LaunchArguments};
use horizon_mod_wasm::Refusal;
use mod_api::__private::game::Fields;
use std::collections::BTreeMap;
use std::env;

fn main() {
    horizon_guest_stack::run_main(|| {
        horizon_mod_host::exit_if_compile_child();
        assert_eq!(
            env!("HORIZON_GAME_BUILD_ID"),
            horizon_mod_host::GAME_BUILD_ID
        );
        let mode = env::args().nth(1).unwrap();
        let game = env::current_dir().unwrap();
        let hmod = game.join("horizon-mods/slimefun.hmod");
        assert!(hmod.is_file());
        let launch =
            LaunchArguments::parse(["--dedicated".to_owned()].into_iter(), &game, &game, None)
                .unwrap();
        assert_eq!(launch.installation_side(), Side::Server);
        mod_api::__private::initialize().unwrap();
        let (mut loaded, reads) = horizon_mod_wasm::load_installed(&launch, &game);
        if matches!(mode.as_str(), "--inspect-siblings" | "--developer-example") {
            // Initialize only isolated WASM packages in an empty directory, then exit.
            // No game callbacks, saves, private configs, operators or client accounts.
            if !loaded.refused.is_empty() {
                for (id, reason) in &loaded.refused {
                    let kind = match reason {
                        Refusal::MissingDependency { .. } => "dependency",
                        Refusal::DependencyRefused { .. } => "rejected-dependency",
                        Refusal::Toolchain { .. } => "toolchain",
                        Refusal::Internals => "internals",
                        Refusal::DependencyOrder { .. } => "dependency-order",
                        Refusal::LinkedAgainst { .. } => "linked-dependency",
                        Refusal::Denied { .. } => "denied-call",
                        Refusal::MixedGroup { .. } => "mixed-group",
                        Refusal::Memory { .. } => "memory",
                        Refusal::CompileSetting(_) | Refusal::CompileUnavailable { .. } => {
                            "compile-settings"
                        }
                        Refusal::Layout { .. } => "layout",
                        Refusal::Call { .. } => "API-call",
                        Refusal::Runtime(_) => "runtime",
                        Refusal::CompileTimeout { .. } => "compile-timeout",
                        Refusal::Package(_) => "package",
                        Refusal::NoStd => "missing-std",
                        _ => "other",
                    };
                    if ["slimefun", "lifeskills", "pigeon_structures"].contains(&id.as_str()) {
                        println!("WASM refused {id} {kind}");
                        if let Refusal::Call { call, changed } = reason {
                            if call.len() < 130
                                && call
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
                            {
                                println!("API {call} changed={changed}");
                            }
                        }
                    }
                }
                std::process::exit(41);
            }
            let manifests: Vec<_> = loaded.manifests.iter().collect();
            let mut names: Vec<_> = manifests.iter().map(|m| m.id.as_str()).collect();
            names.sort_unstable();
            if mode == "--developer-example" {
                assert_eq!(names, ["slimefun", "welcome_example"]);
            } else {
                let mut expected = vec!["slimefun"];
                for other in ["lifeskills", "pigeon_structures"] {
                    if game
                        .join("horizon-mods")
                        .join(format!("{other}.hmod"))
                        .is_file()
                    {
                        expected.push(other);
                    }
                }
                expected.sort_unstable();
                assert!(expected.len() >= 2);
                assert_eq!(names, expected);
            }
            let initialized = names.join(", ");
            let overrides = dependencies::Overrides::read(&game.join(mod_list::DIR)).unwrap();
            let order =
                dependencies::resolve_manifests(&manifests, Side::Server, &overrides).unwrap();
            let mut entries: BTreeMap<_, _> =
                loaded.mods.drain(..).map(|e| (e.fields().id, e)).collect();
            let mut inventory = Vec::new();
            let mods: Vec<_> = order
                .order
                .iter()
                .map(|&i| {
                    let m = manifests[i];
                    assert_eq!(m.side, Side::Server);
                    inventory.push(mod_api::PackageInfo::new(
                        m.id.clone(),
                        m.version.clone(),
                        mod_api::PackageKind::Code,
                        mod_api::Side::Server,
                        vec![m.id.clone()],
                        Vec::new(),
                    ));
                    entries.remove(m.id.as_str()).unwrap()
                })
                .collect();
            assert_eq!(mods.len(), names.len());
            mod_api::__private::install(mods.into());
            if loaded.initialize(&inventory).is_err() {
                println!("WASM initialization rejected");
                std::process::exit(42);
            }
            if mode == "--developer-example" {
                let mut ids = mod_api::__private::listening_mods(mod_api::HookId::PlayerLoggedIn);
                ids.sort_unstable();
                assert_eq!(ids, ["slimefun", "welcome_example"]);
                let cmds = mod_api::__private::listening_mods(mod_api::HookId::RegisterCommands);
                assert_eq!(cmds, ["slimefun"]);
                println!("WASM welcome_example and Slimefun login listeners registered");
            } else {
                println!("WASM initialized {initialized}");
            }
            return;
        }
        assert!(loaded.mods.is_empty() && loaded.manifests.is_empty());
        let listed = reads.get(&hmod).expect("package must be discovered");
        if mode == "--disabled" {
            assert_eq!(listed.unwrap().manifest.id, "slimefun");
            assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
        } else {
            assert_eq!(loaded.refused.len(), 1, "{:?}", loaded.refused);
            let (id, refusal) = &loaded.refused[0];
            assert_eq!(id, "slimefun");
            match (mode.as_str(), refusal) {
                ("--no-std", Refusal::NoStd) => {}
                ("--bad-digest", Refusal::Package(why)) if why.contains("sha512") => {}
                _ => panic!("unexpected refusal {refusal} for {mode}"),
            }
        }
        println!("Checked Slimefun {mode}, zero plugins loaded");
    });
}
