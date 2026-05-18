//! 图形渲染算法测试

use chrono::Local;
use git2::Oid;
use keifu::git::{build_graph, graph::CellType, BranchInfo, CommitInfo};

fn make_oid(id: &str) -> Oid {
    // 将 id 转换为 40 位十六进制哈希
    let hash = format!(
        "{:0>40x}",
        id.bytes()
            .fold(0u128, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u128))
    );
    Oid::from_str(&hash[..40]).unwrap()
}

fn make_commit(id: &str, parents: Vec<&str>) -> CommitInfo {
    CommitInfo {
        oid: make_oid(id),
        short_id: id.to_string(),
        author_name: "test".to_string(),
        author_email: "test@example.com".to_string(),
        timestamp: Local::now(),
        message: format!("提交 {}", id),
        full_message: format!("提交 {}", id),
        parent_oids: parents.into_iter().map(make_oid).collect(),
    }
}

fn make_branch(name: &str, tip: &str, is_head: bool) -> BranchInfo {
    BranchInfo {
        name: name.to_string(),
        tip_oid: make_oid(tip),
        is_head,
        is_remote: false,
        upstream: None,
    }
}

fn render_cells(cells: &[CellType]) -> String {
    cells
        .iter()
        .map(|c| match c {
            CellType::Empty => ' ',
            CellType::Pipe(_) => '│',
            CellType::Commit(_) => '○',
            CellType::BranchRight(_) => '╭',
            CellType::BranchLeft(_) => '╮',
            CellType::MergeRight(_) => '╰',
            CellType::MergeLeft(_) => '╯',
            CellType::Horizontal(_) => '─',
            CellType::HorizontalPipe(_, _) => '┼',
            CellType::TeeRight(_) => '├',
            CellType::TeeLeft(_) => '┤',
            CellType::TeeUp(_) => '┴',
        })
        .collect()
}

fn get_short_id(node: &keifu::git::graph::GraphNode) -> String {
    node.commit
        .as_ref()
        .map(|c| c.short_id.clone())
        .unwrap_or_else(|| "(连接线)".to_string())
}

#[test]
fn test_linear_history() {
    // C3 -> C2 -> C1
    let commits = vec![
        make_commit("c3", vec!["c2"]),
        make_commit("c2", vec!["c1"]),
        make_commit("c1", vec![]),
    ];
    let branches = vec![make_branch("main", "c3", true)];

    let layout = build_graph(&commits, &branches, None, None);

    println!("线性历史:");
    for node in &layout.nodes {
        println!("  {} -> {}", get_short_id(node), render_cells(&node.cells));
    }

    assert_eq!(layout.max_lane, 0);
    // 所有提交都应该在通道 0 上
    for node in &layout.nodes {
        assert_eq!(node.lane, 0);
    }
}

#[test]
fn test_simple_branch_merge() {
    // C4 (合并提交) -> C3, C2
    // C3 -> C1
    // C2 -> C1
    // C1 (根提交)
    let commits = vec![
        make_commit("c4", vec!["c3", "c2"]), // 合并提交
        make_commit("c3", vec!["c1"]),       // 主分支
        make_commit("c2", vec!["c1"]),       // 特性分支
        make_commit("c1", vec![]),           // 根提交
    ];
    let branches = vec![
        make_branch("main", "c4", true),
        make_branch("feature", "c2", false),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n简单分支合并:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> {}",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }

    // 仅提取提交节点（排除连接线行）
    let commit_nodes: Vec<_> = layout.nodes.iter().filter(|n| n.commit.is_some()).collect();

    // C4 应在通道 0，有一条指向 C2 的分支
    assert_eq!(commit_nodes[0].lane, 0); // C4
                                         // C3 应在通道 0
    assert_eq!(commit_nodes[1].lane, 0); // C3
                                         // C2 应在通道 1（独立分支）
    assert_eq!(commit_nodes[2].lane, 1); // C2
                                         // C1 应在通道 0
    assert_eq!(commit_nodes[3].lane, 0); // C1
}

#[test]
fn test_multiple_merges() {
    // C7 (合并提交) -> C6, C5
    // C6 -> C4
    // C5 -> C4
    // C4 (合并提交) -> C3, C2
    // C3 -> C1
    // C2 -> C1
    // C1 (根提交)
    let commits = vec![
        make_commit("c7", vec!["c6", "c5"]),
        make_commit("c6", vec!["c4"]),
        make_commit("c5", vec!["c4"]),
        make_commit("c4", vec!["c3", "c2"]),
        make_commit("c3", vec!["c1"]),
        make_commit("c2", vec!["c1"]),
        make_commit("c1", vec![]),
    ];
    let branches = vec![
        make_branch("main", "c7", true),
        make_branch("feature", "c5", false),
        make_branch("develop", "c2", false),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n多次合并:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }

    // 预期输出:
    // C7 lane=0 -> '○─╭ '  (合并: C6 在 0，C5 在 1)
    // C6 lane=0 -> '○ │ '  (main 继续，feature 保持在 1)
    // C5 lane=1 -> '│─○ '  (feature，main 管道)
    // C4 lane=0 -> '○─╭ '  (合并: C3 在 0，C2 在 1)
    // C3 lane=0 -> '○ │ '  (main 继续)
    // C2 lane=1 -> '│─○ '  (develop)
    // C1 lane=0 -> '○   '  (根提交)
}

#[test]
fn test_cell_structure() {
    // 详细检查一个简单合并的单元格结构
    let commits = vec![
        make_commit("m1", vec!["a1", "b1"]), // 合并提交
        make_commit("a1", vec!["r1"]),       // main
        make_commit("b1", vec!["r1"]),       // 分支
        make_commit("r1", vec![]),           // 根提交
    ];
    let branches = vec![make_branch("main", "m1", true)];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n单元格结构分析:");
    for node in &layout.nodes {
        println!("  {} 单元格: {:?}", get_short_id(node), node.cells);
    }

    // 检查 m1 的单元格结构
    let m1_cells = &layout.nodes[0].cells;
    println!("  m1 渲染: '{}'", render_cells(m1_cells));

    // m1 是通道 0 上的一个提交，有一条连接到通道 1 的分支线
    // CellType 存储颜色索引，因此仅验证单元格类型
    assert!(
        matches!(m1_cells.first(), Some(CellType::Commit(_))),
        "m1 cell[0] 应为 Commit，得到 {:?}",
        m1_cells.first()
    );
}

#[test]
fn test_octopus_merge() {
    // 章鱼合并（3 个及以上父提交）
    // M -> A, B, C
    // A -> R
    // B -> R
    // C -> R
    // R (根提交)
    let commits = vec![
        make_commit("M", vec!["A", "B", "C"]),
        make_commit("A", vec!["R"]),
        make_commit("B", vec!["R"]),
        make_commit("C", vec!["R"]),
        make_commit("R", vec![]),
    ];
    let branches = vec![
        make_branch("main", "M", true),
        make_branch("branch-b", "B", false),
        make_branch("branch-c", "C", false),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n章鱼合并:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }
}

#[test]
fn test_parallel_branches() {
    // 并行分支
    // M2 (合并提交) -> A2, B2
    // A2 -> A1
    // B2 -> B1
    // A1 -> M1
    // B1 -> M1
    // M1 (合并提交) -> R, X
    // X -> R
    // R (根提交)
    let commits = vec![
        make_commit("M2", vec!["A2", "B2"]),
        make_commit("A2", vec!["A1"]),
        make_commit("B2", vec!["B1"]),
        make_commit("A1", vec!["M1"]),
        make_commit("B1", vec!["M1"]),
        make_commit("M1", vec!["R", "X"]),
        make_commit("X", vec!["R"]),
        make_commit("R", vec![]),
    ];
    let branches = vec![make_branch("main", "M2", true)];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n并行分支:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }
}

#[test]
fn test_many_active_lanes() {
    // 同时激活多个通道
    // HEAD -> M
    // M (合并提交) -> A, B, C, D
    // A -> R
    // B -> R
    // C -> R
    // D -> R
    // R (根提交)
    let commits = vec![
        make_commit("HEAD", vec!["M"]),
        make_commit("M", vec!["A", "B", "C", "D"]),
        make_commit("A", vec!["R"]),
        make_commit("B", vec!["R"]),
        make_commit("C", vec!["R"]),
        make_commit("D", vec!["R"]),
        make_commit("R", vec![]),
    ];
    let branches = vec![
        make_branch("main", "HEAD", true),
        make_branch("b", "B", false),
        make_branch("c", "C", false),
        make_branch("d", "D", false),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n多条活跃通道:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }

    // max_lane 应至少为 3（4 个分支合并）
    assert!(
        layout.max_lane >= 3,
        "期望 max_lane >= 3，实际得到 {}",
        layout.max_lane
    );
}

#[test]
fn test_chained_merges_different_branches() {
    // 模拟 keifu-demo 结构，其中:
    // - cdd4866 (main) 合并 0c8f4c0 和 41654ad
    // - 0c8f4c0 合并 0e9a974 和 713c464
    // - 334c592 (develop) 合并 7e6637e 和 41654ad
    //
    // 问题是: 从 cdd4866 到 0c8f4c0 的线条没有绘制，
    // 因为在处理 cdd4866 时通道被错误释放。
    //
    // 结构（拓扑顺序）:
    // cdd4866 -> 0c8f4c0, 41654ad
    // 334c592 -> 7e6637e, 41654ad
    // 41654ad -> root
    // 7e6637e -> root
    // 0c8f4c0 -> root, 713c464
    // 713c464 -> root
    // root
    let commits = vec![
        make_commit("main-merge", vec!["feature-merge", "release"]), // cdd4866
        make_commit("develop-merge", vec!["develop", "release"]),    // 334c592
        make_commit("release", vec!["root"]),                        // 41654ad
        make_commit("develop", vec!["root"]),                        // 7e6637e
        make_commit("feature-merge", vec!["root", "hotfix"]),        // 0c8f4c0
        make_commit("hotfix", vec!["root"]),                         // 713c464
        make_commit("root", vec![]),                                 // 0e9a974
    ];
    let branches = vec![
        make_branch("main", "main-merge", false),
        make_branch("develop", "develop-merge", true),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n链式合并 (keifu-demo 结构):");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }

    // 找到 main-merge 和 feature-merge 节点
    let main_merge_idx = layout
        .nodes
        .iter()
        .position(|n| {
            n.commit
                .as_ref()
                .map(|c| c.short_id == "main-merge")
                .unwrap_or(false)
        })
        .expect("未找到 main-merge");
    let feature_merge_idx = layout
        .nodes
        .iter()
        .position(|n| {
            n.commit
                .as_ref()
                .map(|c| c.short_id == "feature-merge")
                .unwrap_or(false)
        })
        .expect("未找到 feature-merge");

    // 统计 main-merge 通道上两个提交之间的管道单元格数量
    let main_merge_lane = layout.nodes[main_merge_idx].lane;
    let mut pipe_count = 0;
    for idx in (main_merge_idx + 1)..feature_merge_idx {
        let cell_idx = main_merge_lane * 2;
        if let Some(cell) = layout.nodes[idx].cells.get(cell_idx) {
            if matches!(cell, CellType::Pipe(_)) {
                pipe_count += 1;
            }
        }
    }

    // 至少应有一个管道连接 main-merge 到 feature-merge
    // (这曾经是一个 bug: 通道被释放，没有绘制管道)
    assert!(
        pipe_count > 0 || main_merge_idx + 1 == feature_merge_idx,
        "期望有管道单元格连接 main-merge 到 feature-merge，在 {} 个节点之间发现 {} 个管道",
        feature_merge_idx - main_merge_idx - 1,
        pipe_count
    );
}

#[test]
fn test_hotfix_merged_into_multiple_branches() {
    // 模拟 713c464 场景，其中热修复被合并到多个分支:
    // - ad98589 (release 合并) 合并 a4b5efb 和 713c464
    // - 0c8f4c0 (main 合并) 合并 0e9a974 和 713c464
    // 713c464 是一个分叉点（有 2 个子节点），通过第二父提交关系建立
    //
    // 结构:
    // release-merge -> version-bump, hotfix
    // main-merge -> base, hotfix
    // version-bump -> base
    // hotfix -> base
    // base (根提交)
    let commits = vec![
        make_commit("release-merge", vec!["version-bump", "hotfix"]), // ad98589
        make_commit("main-merge", vec!["base", "hotfix"]),            // 0c8f4c0
        make_commit("version-bump", vec!["base"]),                    // a4b5efb
        make_commit("hotfix", vec!["base"]),                          // 713c464
        make_commit("base", vec![]),                                  // 根提交
    ];
    let branches = vec![
        make_branch("release", "release-merge", false),
        make_branch("main", "main-merge", true),
        make_branch("hotfix", "hotfix", false),
    ];

    let layout = build_graph(&commits, &branches, None, None);

    println!("\n热修复合并到多个分支:");
    for node in &layout.nodes {
        println!(
            "  {} lane={} -> '{}'",
            get_short_id(node),
            node.lane,
            render_cells(&node.cells)
        );
    }

    // 找到 hotfix 和 main-merge 节点
    let hotfix_idx = layout
        .nodes
        .iter()
        .position(|n| {
            n.commit
                .as_ref()
                .map(|c| c.short_id == "hotfix")
                .unwrap_or(false)
        })
        .expect("未找到 hotfix");
    let main_merge_idx = layout
        .nodes
        .iter()
        .position(|n| {
            n.commit
                .as_ref()
                .map(|c| c.short_id == "main-merge")
                .unwrap_or(false)
        })
        .expect("未找到 main-merge");

    // 检查 main-merge 行是否有直接连接到 hotfix
    // 连接应直接绘制在提交行上（TeeRight 在 hotfix 通道）
    let main_merge_cells = &layout.nodes[main_merge_idx].cells;
    let has_direct_connection = main_merge_cells
        .iter()
        .any(|c| matches!(c, CellType::TeeRight(_)));

    assert!(
        has_direct_connection,
        "期望在 main-merge 行有直接连接 (TeeRight) 到 hotfix 通道。单元格: {:?}",
        main_merge_cells
    );

    // 通过检查管道单元格验证线条从 main-merge 延续到 hotfix
    let hotfix_lane = layout.nodes[hotfix_idx].lane;
    let mut has_continuous_line = true;
    for idx in (main_merge_idx + 1)..hotfix_idx {
        let cell_idx = hotfix_lane * 2;
        if let Some(cell) = layout.nodes[idx].cells.get(cell_idx) {
            if !matches!(cell, CellType::Pipe(_) | CellType::Commit(_)) {
                has_continuous_line = false;
                break;
            }
        }
    }

    assert!(
        has_continuous_line,
        "期望从 main-merge 到 hotfix 有连续的管道线"
    );
}