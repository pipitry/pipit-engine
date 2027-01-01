//! Bounded workspace graph, shared verbatim by the offline auditor and Kani.
//! Bit i denotes the package at index i. No allocator, filesystem or Cargo types.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Core,
    Extension,
    Facade,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    Ready,
    PendingReview,
}

#[derive(Clone, Copy)]
pub struct Node {
    pub kind: Kind,
    pub release: Release,
    /// Index of the family root. Only used for extensions.
    pub family: usize,
    pub dependencies: u64,
    /// Family root indices, not dependency aliases.
    pub declared: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    InvalidIndex,
    CoreBoundary(usize, usize),
    GraphicsBoundary(usize, usize),
    OfflineBoundary(usize),
    HandleBoundary(usize),
    HostBoundary(usize, usize),
    FacadeBoundary(usize, usize),
    Pending(usize, usize),
    Undeclared(usize, usize),
    Unused(usize, usize),
    Cycle(usize),
}

fn edges(nodes: &[Node], source: usize) -> Result<(), Fault> {
    let node = nodes[source];
    let mut used = 0;
    for (target, dep) in nodes.iter().enumerate() {
        if node.dependencies & (1 << target) == 0 {
            continue;
        }
        if node.kind == Kind::Core && dep.kind != Kind::Core {
            return Err(Fault::CoreBoundary(source, target));
        }
        if node.kind != Kind::Host && dep.kind == Kind::Facade {
            return Err(Fault::FacadeBoundary(source, target));
        }
        if node.kind != Kind::Host && dep.kind == Kind::Host {
            return Err(Fault::HostBoundary(source, target));
        }
        if node.release == Release::Ready && dep.release == Release::PendingReview {
            return Err(Fault::Pending(source, target));
        }
        if node.kind == Kind::Extension && dep.kind == Kind::Extension && node.family != dep.family
        {
            let bit = 1 << dep.family;
            if node.declared & bit == 0 {
                return Err(Fault::Undeclared(source, target));
            }
            used |= bit;
        }
    }
    let unused = node.declared & !used;
    if unused != 0 {
        return Err(Fault::Unused(source, unused.trailing_zeros() as usize));
    }
    Ok(())
}

/// Return package indices in dependency-first order, breaking ties by input
/// index. Reject invalid masks before any indexing or shifts. The same check
/// runs on the family quotient to catch cycles split over independent helpers.
pub fn validate<const N: usize>(nodes: &[Node]) -> Result<[usize; N], Fault> {
    let count = nodes.len();
    if count > N || count > u64::BITS as usize {
        return Err(Fault::InvalidIndex);
    }
    for node in nodes {
        if node.family >= count || count < 64 && (node.dependencies | node.declared) >> count != 0 {
            return Err(Fault::InvalidIndex);
        }
    }
    for i in 0..count {
        edges(nodes, i)?;
    }
    let mut order = [0; N];
    let mut done = 0u64;
    for slot in &mut order[..count] {
        let mut next = None;
        for (i, node) in nodes.iter().enumerate() {
            if done & (1 << i) == 0 && node.dependencies & !done == 0 {
                next = Some(i);
                break;
            }
        }
        let i = next.ok_or_else(|| Fault::Cycle((!done).trailing_zeros() as usize))?;
        done |= 1 << i;
        *slot = i;
    }
    Ok(order)
}

/// A separate projection: backend membership is orthogonal to package kind.
/// Only workspace edges enter this graph. The auditor also checks external
/// dependencies, manifest tables, lock entries and resolved feature sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsRole {
    Contract,
    Shader,
    Sdl,
    Alternate,
    Consumer,
    Other,
}

/// Projection of a direct raw-window-handle edge. The auditor separately
/// checks dependency identity, gate contents and the resolved feature sets.
pub fn handles(
    i: usize,
    role: GraphicsRole,
    optional: bool,
    window_only: bool,
) -> Result<(), Fault> {
    match role {
        GraphicsRole::Sdl if optional && window_only => Ok(()),
        GraphicsRole::Alternate if !optional && !window_only => Ok(()),
        _ => Err(Fault::HandleBoundary(i)),
    }
}

#[cfg(kani)]
#[kani::proof]
fn proof_handle_owners_and_gates() {
    use GraphicsRole::*;
    let optional = kani::any();
    let gated = kani::any();
    let role = match kani::any::<u8>() {
        0 => Contract,
        1 => Shader,
        2 => Sdl,
        3 => Alternate,
        4 => Consumer,
        _ => Other,
    };
    let accepted = handles(0, role, optional, gated).is_ok();
    kani::cover!(accepted && role == Sdl);
    kani::cover!(accepted && role == Alternate);
    kani::cover!(role == Consumer && !accepted);
    assert!(
        accepted
            == ((role == Sdl && optional && gated) || (role == Alternate && !optional && !gated))
    );
}

/// Compute the transitive closure by admitting one intermediate at a time.
pub fn graphics(nodes: &[Node], roles: &[GraphicsRole]) -> Result<(), Fault> {
    use GraphicsRole::*;
    let n = nodes.len();
    if roles.len() != n || n > 64 {
        return Err(Fault::InvalidIndex);
    }
    let mut closure = [0u64; 64];
    for (i, node) in nodes.iter().enumerate() {
        if n < 64 && node.dependencies >> n != 0 {
            return Err(Fault::InvalidIndex);
        }
        closure[i] = node.dependencies;
    }
    for via in 0..n {
        let next = closure[via];
        for row in &mut closure[..n] {
            if *row & (1 << via) != 0 {
                *row |= next;
            }
        }
    }
    for (i, &source) in roles.iter().enumerate() {
        for (j, &target) in roles.iter().enumerate() {
            if closure[i] & (1 << j) != 0
                && match source {
                    Contract => target != Shader,
                    Sdl | Consumer => target == Alternate,
                    Alternate => target == Sdl,
                    _ => false,
                }
            {
                return Err(Fault::GraphicsBoundary(i, j));
            }
        }
    }
    Ok(())
}

/// Metadata projections, not inferred from the workspace dependency bits:
/// Naga is external; the two PSHD capabilities are features on a local edge.
/// No workspace package may consume the compiler as a helper, even indirectly.
pub fn offline(
    nodes: &[Node],
    compiler: Option<usize>,
    alternate: Option<usize>,
    naga: u64,
    encode: u64,
    portable: u64,
) -> Result<(), Fault> {
    let n = nodes.len();
    if n > 64
        || compiler.is_some_and(|i| i >= n)
        || alternate.is_some_and(|i| i >= n)
        || compiler.is_some() && compiler == alternate
    {
        return Err(Fault::InvalidIndex);
    }
    let owner = compiler.map_or(0, |i| 1u64 << i);
    let native = alternate.map_or(0, |i| 1u64 << i);
    let mismatch = (naga ^ (owner | native)) | (encode ^ owner) | (portable ^ (owner | native));
    if mismatch != 0 {
        let i = mismatch.trailing_zeros() as usize;
        return Err(if i < n {
            Fault::OfflineBoundary(i)
        } else {
            Fault::InvalidIndex
        });
    }
    for (i, node) in nodes.iter().enumerate() {
        if node.dependencies & owner != 0 {
            return Err(Fault::OfflineBoundary(i));
        }
    }
    Ok(())
}

// Independent reachability oracle: each round adds one hop. Any reachable
// pair has a simple path of length < N (a shortest cycle has length <= N).
#[cfg(kani)]
const SIZE: usize = 3;

#[cfg(kani)]
fn symbolic() -> [Node; SIZE] {
    core::array::from_fn(|_| Node {
        kind: if kani::any() {
            Kind::Core
        } else if kani::any() {
            Kind::Extension
        } else if kani::any() {
            Kind::Facade
        } else {
            Kind::Host
        },
        release: if kani::any() {
            Release::Ready
        } else {
            Release::PendingReview
        },
        family: usize::from(kani::any::<u8>() % 3),
        dependencies: u64::from(kani::any::<u8>() & 7),
        declared: u64::from(kani::any::<u8>() & 7),
    })
}

#[cfg(kani)]
fn reaches(nodes: &[Node; SIZE], from: usize, to: usize) -> bool {
    let mut seen = nodes[from].dependencies;
    for _ in 1..SIZE {
        let previous = seen;
        for (i, node) in nodes.iter().enumerate() {
            if previous & (1 << i) != 0 {
                seen |= node.dependencies;
            }
        }
    }
    seen & (1 << to) != 0
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_offline_capabilities_do_not_reach_runtime() {
    let nodes = symbolic();
    let mask = || u64::from(kani::any::<u8>() & 7);
    let (naga, encode, portable) = (mask(), mask(), mask());
    let compiler = kani::any::<bool>().then_some(2);
    let alternate = kani::any::<bool>().then_some(1);
    let accepted = offline(&nodes, compiler, alternate, naga, encode, portable).is_ok();
    kani::cover!(accepted && naga == 4 && nodes[2].dependencies == 1);
    kani::cover!(!accepted && naga == 5 && encode == 4 && portable == 4);
    kani::cover!(!accepted && nodes[0].dependencies == 2 && nodes[1].dependencies == 4);
    if accepted {
        for root in 0..SIZE {
            for destination in 0..SIZE {
                if (naga | encode | portable) & (1 << destination) != 0 {
                    assert!(Some(destination) == compiler || Some(destination) == alternate);
                    if Some(destination) == compiler {
                        assert!(!reaches(&nodes, root, destination));
                    }
                }
            }
        }
        assert!(naga == portable);
        assert!((encode != 0) == compiler.is_some());
        assert!((naga & !encode != 0) == alternate.is_some());
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_gpu_contract_never_reaches_driver() {
    use GraphicsRole::*;
    let nodes = symbolic();
    let roles = [
        Contract,
        if kani::any() { Shader } else { Other },
        if kani::any() { Sdl } else { Alternate },
    ];
    let accepted = graphics(&nodes, &roles).is_ok();
    kani::cover!(accepted && reaches(&nodes, 0, 1));
    kani::cover!(!accepted && nodes[0].dependencies == 2 && nodes[1].dependencies == 4);
    if accepted {
        for (i, &role) in roles.iter().enumerate() {
            assert!(!reaches(&nodes, 0, i) || role == Shader);
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_submitters_never_reach_alternate_backend() {
    use GraphicsRole::*;
    let nodes = symbolic();
    let roles = [Consumer, if kani::any() { Sdl } else { Other }, Alternate];
    let accepted = graphics(&nodes, &roles).is_ok();
    kani::cover!(accepted && roles[1] == Sdl && reaches(&nodes, 0, 1));
    kani::cover!(!accepted && nodes[0].dependencies == 2 && nodes[1].dependencies == 4);
    if accepted {
        assert!(!reaches(&nodes, 0, 2));
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_graphics_backends_are_independent() {
    use GraphicsRole::*;
    let nodes = symbolic();
    let roles = [Sdl, if kani::any() { Contract } else { Other }, Alternate];
    let accepted = graphics(&nodes, &roles).is_ok();
    kani::cover!(
        accepted
            && roles[1] == Contract
            && nodes[0].dependencies == 2
            && nodes[2].dependencies == 2
    );
    kani::cover!(!accepted && nodes[2].dependencies == 2 && nodes[1].dependencies == 1);
    if accepted {
        assert!(!reaches(&nodes, 0, 2));
        assert!(!reaches(&nodes, 2, 0));
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_core_never_reaches_extension_or_host() {
    let nodes = symbolic();
    let result = validate::<SIZE>(&nodes);
    kani::cover!(matches!(result, Err(Fault::CoreBoundary(..))));
    if result.is_ok() {
        let mut nontrivial = false;
        for (i, node) in nodes.iter().enumerate() {
            for (j, dep) in nodes.iter().enumerate() {
                if node.kind == Kind::Core && reaches(&nodes, i, j) {
                    assert!(dep.kind == Kind::Core);
                    nontrivial |= node.dependencies & (1 << j) == 0;
                }
            }
        }
        kani::cover!(nontrivial);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_extension_dag_acyclic_and_topo_order() {
    let nodes = symbolic();
    let result = validate::<SIZE>(&nodes);
    kani::cover!(matches!(result, Err(Fault::Cycle(_))));
    if let Ok(order) = result {
        let mut position = [SIZE; SIZE];
        for (i, &id) in order.iter().enumerate() {
            assert!(position[id] == SIZE);
            position[id] = i;
        }
        for (i, node) in nodes.iter().enumerate() {
            assert!(position[i] < SIZE && !reaches(&nodes, i, i));
            for j in 0..SIZE {
                if node.dependencies & (1 << j) != 0 {
                    assert!(position[j] < position[i]);
                }
            }
        }
        kani::cover!(
            nodes[0].kind == Kind::Extension
                && nodes[0].dependencies == 2
                && nodes[1].kind == Kind::Extension
                && nodes[1].dependencies == 4
        );
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_cross_extension_edges_explicitly_declared() {
    let nodes = symbolic();
    let result = validate::<SIZE>(&nodes);
    kani::cover!(matches!(result, Err(Fault::Undeclared(..))));
    if result.is_ok() {
        let mut cross = false;
        for node in nodes {
            for (j, dep) in nodes.iter().enumerate() {
                if node.kind == Kind::Extension
                    && dep.kind == Kind::Extension
                    && node.family != dep.family
                    && node.dependencies & (1 << j) != 0
                {
                    assert!(node.declared & (1 << dep.family) != 0);
                    cross = true;
                }
            }
        }
        kani::cover!(cross);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_facade_is_above_core_and_extensions() {
    let nodes = symbolic();
    let result = validate::<SIZE>(&nodes);
    kani::cover!(matches!(result, Err(Fault::FacadeBoundary(..))));
    if result.is_ok() {
        for (i, node) in nodes.iter().enumerate() {
            for (j, dep) in nodes.iter().enumerate() {
                if node.kind != Kind::Host && reaches(&nodes, i, j) {
                    assert!(matches!(dep.kind, Kind::Core | Kind::Extension));
                }
            }
        }
        kani::cover!(
            nodes[0].kind == Kind::Facade
                && nodes[1].kind == Kind::Extension
                && nodes[2].kind == Kind::Core
                && nodes[0].dependencies == 6
        );
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn proof_release_license_monotonicity() {
    let nodes = symbolic();
    let result = validate::<SIZE>(&nodes);
    kani::cover!(matches!(result, Err(Fault::Pending(..))));
    if result.is_ok() {
        let mut trusted = false;
        for (i, node) in nodes.iter().enumerate() {
            for (j, dep) in nodes.iter().enumerate() {
                if node.release == Release::Ready && reaches(&nodes, i, j) {
                    assert!(dep.release == Release::Ready);
                    trusted |= node.dependencies & (1 << j) == 0;
                }
            }
        }
        kani::cover!(trusted);
    }
}
