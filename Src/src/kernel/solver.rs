use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::model::{Bundle, CourseNode, PathCost, Plan, PlanStep, Role, StepOp, Topology};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Schedule {
    hold: BTreeMap<String, String>,
}

impl Schedule {
    fn from_selected(nodes: &[CourseNode]) -> Self {
        let mut hold = BTreeMap::new();
        for node in nodes {
            if node.selected {
                hold.insert(group_of(node), node.teaching_class_id.clone());
            }
        }
        Self { hold }
    }

    fn get(&self, group: &str) -> Option<&str> {
        self.hold.get(group).map(String::as_str)
    }

    fn holds(&self, id: &str) -> bool {
        self.hold.values().any(|value| value == id)
    }

    fn held_ids(&self) -> Vec<String> {
        self.hold.values().cloned().collect()
    }

    fn sorted_ids(&self) -> Vec<String> {
        let mut ids = self.held_ids();
        ids.sort();
        ids
    }

    fn key(&self) -> String {
        self.hold
            .iter()
            .map(|(group, id)| format!("{group}={id}"))
            .collect::<Vec<_>>()
            .join(";")
    }

    fn without(&self, id: &str, group: &str) -> Self {
        let mut next = self.clone();
        if next.get(group) == Some(id) {
            next.hold.remove(group);
        }
        next
    }

    fn with(&self, id: &str, group: &str) -> Self {
        let mut next = self.clone();
        next.hold.insert(group.to_string(), id.to_string());
        next
    }
}

struct Solver<'a> {
    topology: &'a Topology,
    by_id: HashMap<String, &'a CourseNode>,
    groups: Vec<String>,
    rank: HashMap<String, i32>,
    role: HashMap<String, Role>,
    restore: HashMap<String, String>,
    allow_empty: HashSet<String>,
    intentional_empty: HashSet<String>,
    must_improve: HashSet<String>,
    start: Schedule,
}

pub struct QuickClass {
    pub teaching_class_id: String,
    pub course_number: String,
    pub kind: crate::api::CourseKind,
    pub kind_resolved: bool,
}

pub fn simple_plan(name: &str, drop: Option<QuickClass>, add: Option<QuickClass>) -> Plan {
    if drop.is_none() && add.is_none() {
        return Plan::failed(name, "请至少勾选退课或选课", Topology::default());
    }
    if drop.as_ref().map(|item| item.teaching_class_id.as_str())
        == add.as_ref().map(|item| item.teaching_class_id.as_str())
    {
        return Plan::failed(name, "退课和选课不能是同一个教学班", Topology::default());
    }
    let mut topology = Topology {
        name: name.to_string(),
        ..Topology::default()
    };
    if let Some(item) = drop.as_ref() {
        let group = nonempty_group(&item.course_number, &item.teaching_class_id);
        topology.nodes.push(CourseNode {
            teaching_class_id: item.teaching_class_id.clone(),
            label: item.teaching_class_id.clone(),
            group: group.clone(),
            course_number: item.course_number.clone(),
            kind: item.kind,
            kind_resolved: item.kind_resolved,
            selected: true,
            target: false,
            rank: 2,
            ..CourseNode::default()
        });
        if add.is_none() {
            topology.allow_empty.push(group);
        }
    }
    if let Some(item) = add.as_ref() {
        let group = nonempty_group(&item.course_number, &item.teaching_class_id);
        topology.nodes.push(CourseNode {
            teaching_class_id: item.teaching_class_id.clone(),
            label: item.teaching_class_id.clone(),
            group,
            course_number: item.course_number.clone(),
            kind: item.kind,
            kind_resolved: item.kind_resolved,
            selected: false,
            target: true,
            rank: 1,
            ..CourseNode::default()
        });
    }
    if let (Some(from), Some(to)) = (drop.as_ref(), add.as_ref()) {
        topology.replace_edges.push((
            from.teaching_class_id.clone(),
            to.teaching_class_id.clone(),
        ));
    }
    solve(&topology)
}

fn nonempty_group(course_number: &str, teaching_class_id: &str) -> String {
    if course_number.trim().is_empty() {
        teaching_class_id.to_string()
    } else {
        course_number.trim().to_string()
    }
}

pub fn solve(topology: &Topology) -> Plan {
    let mut topology = topology.clone();
    normalize(&mut topology);
    if topology.nodes.is_empty() {
        return Plan::failed(topology.name.clone(), "请先加入教学班", topology);
    }
    let solver = Solver::new(&topology);
    solver.run()
}

pub fn quick_topologies(name_prefix: &str, rows: &[CourseNode]) -> Vec<Topology> {
    let mut groups: BTreeMap<String, Vec<CourseNode>> = BTreeMap::new();
    for row in rows {
        if row.teaching_class_id.trim().is_empty() {
            continue;
        }
        let group = if row.group.trim().is_empty() {
            row.teaching_class_id.clone()
        } else {
            row.group.trim().to_string()
        };
        groups.entry(group).or_default().push(row.clone());
    }
    let prefix = if name_prefix.trim().is_empty() {
        "快速抢课"
    } else {
        name_prefix.trim()
    };
    groups
        .into_iter()
        .map(|(group, mut list)| {
            if list.iter().all(|item| item.rank <= 0) {
                for (index, item) in list.iter_mut().enumerate() {
                    item.rank = (index + 1) as i32;
                }
            }
            list.sort_by(|left, right| {
                left.rank
                    .cmp(&right.rank)
                    .then(left.teaching_class_id.cmp(&right.teaching_class_id))
            });
            let to = list
                .iter()
                .map(|item| item.teaching_class_id.clone())
                .collect::<Vec<_>>();
            Topology {
                name: if list.len() == 1 {
                    format!("{prefix} · {}", display(&list[0]))
                } else {
                    format!("{prefix} · {group} ×{}", list.len())
                },
                nodes: list
                    .into_iter()
                    .map(|mut item| {
                        item.group = group.clone();
                        item.target = true;
                        item
                    })
                    .collect(),
                conflicts: Vec::new(),
                replace_edges: Vec::new(),
                bundles: vec![Bundle {
                    id: format!("qg_{group}"),
                    from: Vec::new(),
                    to,
                }],
                allow_empty: Vec::new(),
            }
        })
        .collect()
}

impl<'a> Solver<'a> {
    fn new(topology: &'a Topology) -> Self {
        let mut by_id = HashMap::new();
        let mut groups = BTreeSet::new();
        for node in &topology.nodes {
            by_id.insert(node.teaching_class_id.clone(), node);
            groups.insert(group_of(node));
        }
        let start = Schedule::from_selected(&topology.nodes);
        let mut solver = Self {
            topology,
            by_id,
            groups: groups.into_iter().collect(),
            rank: HashMap::new(),
            role: HashMap::new(),
            restore: HashMap::new(),
            allow_empty: topology.allow_empty.iter().cloned().collect(),
            intentional_empty: HashSet::new(),
            must_improve: HashSet::new(),
            start,
        };
        solver.build_roles();
        solver.build_policy();
        solver
    }

    fn run(&self) -> Plan {
        let candidates = self.enumerate();
        if candidates.is_empty() {
            return Plan::failed(
                self.topology.name.clone(),
                "冲突、替换包或空窗策略下没有合法目标课表",
                self.topology.clone(),
            );
        }

        let mut user: Option<(Schedule, Vec<PlanStep>, PathCost, Vec<i32>)> = None;
        for candidate in &candidates {
            let Some((path, cost)) = self.shortest_path(&self.start, candidate) else {
                continue;
            };
            if !self.path_authorized(&path, candidate) {
                continue;
            }
            let phi = self.user_phi(candidate);
            let better = match &user {
                None => true,
                Some((_, _, best_cost, best_phi)) => {
                    phi < *best_phi || (phi == *best_phi && cost < *best_cost)
                }
            };
            if better {
                user = Some((candidate.clone(), path, cost, phi));
            }
        }
        let Some((user_target, path, cost, _)) = user else {
            return Plan::failed(
                self.topology.name.clone(),
                "存在结构可行目标, 但没有通过退课门禁的可达路径",
                self.topology.clone(),
            );
        };

        let mut theoretical = user_target.clone();
        let mut th_cost = cost.clone();
        let mut th_empty = self.non_allowed_empties(&user_target);
        let mut th_unlock = self.unlock_size(&user_target);
        let mut th_key = user_target.sorted_ids().join(",");
        for candidate in &candidates {
            let Some((cand_path, cand_cost)) = self.shortest_path(&self.start, candidate) else {
                continue;
            };
            if !self.path_authorized(&cand_path, candidate) {
                continue;
            }
            let empties = self.non_allowed_empties(candidate);
            let unlock = self.unlock_size(candidate);
            let key = candidate.sorted_ids().join(",");
            let better = empties < th_empty
                || (empties == th_empty && cand_cost < th_cost)
                || (empties == th_empty && cand_cost == th_cost && unlock < th_unlock)
                || (empties == th_empty
                    && cand_cost == th_cost
                    && unlock == th_unlock
                    && key < th_key);
            if better {
                theoretical = candidate.clone();
                th_cost = cand_cost;
                th_empty = empties;
                th_unlock = unlock;
                th_key = key;
            }
        }

        let mut warnings = Vec::new();
        if user_target.sorted_ids() != theoretical.sorted_ids() {
            warnings.push(format!(
                "理论稳妥目标 [{}], 用户志愿目标 [{}], 路径 {}. 按用户志愿执行, 不改主选",
                theoretical.sorted_ids().join(","),
                user_target.sorted_ids().join(","),
                cost.label()
            ));
        } else {
            warnings.push(format!(
                "用户目标与理论稳妥目标一致: [{}], 路径 {}",
                user_target.sorted_ids().join(","),
                cost.label()
            ));
        }

        let steps = self.linearize(&path, &user_target);
        Plan {
            name: self.topology.name.clone(),
            success: true,
            error: String::new(),
            sequential_only: true,
            steps,
            target: user_target.sorted_ids(),
            theoretical: theoretical.sorted_ids(),
            warnings,
            cost,
            topology: self.topology.clone(),
        }
    }

    fn build_roles(&mut self) {
        for group in &self.groups {
            if let Some(id) = self.start.get(group) {
                self.restore.insert(group.clone(), id.to_string());
            }
        }
        let mut default_rank = HashMap::new();
        for bundle in &self.topology.bundles {
            for (index, id) in bundle.to.iter().enumerate() {
                default_rank.entry(id.clone()).or_insert((index + 1) as i32);
            }
            let restore_rank = bundle.to.len() as i32 + 1;
            for id in &bundle.from {
                default_rank.entry(id.clone()).or_insert(restore_rank);
            }
        }
        for node in &self.topology.nodes {
            let rank = if node.rank > 0 {
                node.rank
            } else {
                *default_rank
                    .get(&node.teaching_class_id)
                    .unwrap_or(if node.selected { &900 } else { &50 })
            };
            self.rank.insert(node.teaching_class_id.clone(), rank);
        }
        for node in &self.topology.nodes {
            let group = group_of(node);
            let role = match self.restore.get(&group) {
                None => {
                    if node.selected {
                        Role::Restore
                    } else {
                        Role::Grab
                    }
                }
                Some(restore) if restore == &node.teaching_class_id => Role::Restore,
                Some(restore) => {
                    let restore_rank = *self.rank.get(restore).unwrap_or(&900);
                    let rank = *self.rank.get(&node.teaching_class_id).unwrap_or(&50);
                    if rank < restore_rank {
                        Role::Grab
                    } else {
                        Role::Fallback
                    }
                }
            };
            self.role.insert(node.teaching_class_id.clone(), role);
        }
    }

    fn build_policy(&mut self) {
        let mut from = HashSet::new();
        let mut to = HashSet::new();
        for bundle in &self.topology.bundles {
            from.extend(bundle.from.iter().cloned());
            to.extend(bundle.to.iter().cloned());
        }
        for group in &self.groups {
            let has_grab = self.topology.nodes.iter().any(|node| {
                group_of(node) == *group && self.role_of(&node.teaching_class_id) == Role::Grab
            });
            let restore = self.restore.get(group).cloned();
            let intentional_empty = restore.as_ref().is_some_and(|id| {
                self.by_id.get(id).is_some_and(|node| !node.target)
                    && !self
                        .topology
                        .nodes
                        .iter()
                        .any(|node| group_of(node) == *group && node.target)
            });
            if intentional_empty {
                self.allow_empty.insert(group.clone());
                self.intentional_empty.insert(group.clone());
            }
            let improve = has_grab
                && self.topology.nodes.iter().any(|node| {
                    group_of(node) == *group
                        && to.contains(&node.teaching_class_id)
                        && self.role_of(&node.teaching_class_id) == Role::Grab
                });
            if improve && !intentional_empty {
                self.must_improve.insert(group.clone());
            }
            if restore
                .as_ref()
                .is_some_and(|id| from.contains(id) && has_grab && !intentional_empty)
            {
                self.must_improve.insert(group.clone());
            }
        }
    }

    fn enumerate(&self) -> Vec<Schedule> {
        let mut options = Vec::new();
        for group in &self.groups {
            let mut opts: Vec<Option<String>> = Vec::new();
            if self.allow_empty.contains(group) || self.start.get(group).is_none() {
                opts.push(None);
            }
            for node in &self.topology.nodes {
                if group_of(node) != *group {
                    continue;
                }
                let relevant = node.selected
                    || node.target
                    || node.rank > 0
                    || self.topology.bundles.iter().any(|bundle| {
                        bundle.from.contains(&node.teaching_class_id)
                            || bundle.to.contains(&node.teaching_class_id)
                    });
                if relevant
                    && !opts
                        .iter()
                        .any(|item| item.as_deref() == Some(&node.teaching_class_id))
                {
                    opts.push(Some(node.teaching_class_id.clone()));
                }
            }
            if let Some(current) = self.start.get(group) {
                if !opts.iter().any(|item| item.as_deref() == Some(current)) {
                    opts.push(Some(current.to_string()));
                }
            }
            if opts.is_empty() {
                opts.push(self.start.get(group).map(str::to_string));
            }
            options.push(opts);
        }
        let mut product = 1usize;
        for opts in &options {
            product = product.saturating_mul(opts.len().max(1));
            if product > 20000 {
                return Vec::new();
            }
        }
        let mut out = Vec::new();
        self.enumerate_rec(0, &options, &mut Schedule::default(), &mut out);
        out
    }

    fn enumerate_rec(
        &self,
        index: usize,
        options: &[Vec<Option<String>>],
        current: &mut Schedule,
        out: &mut Vec<Schedule>,
    ) {
        if index >= self.groups.len() {
            if self.feasible_target(current) {
                out.push(current.clone());
            }
            return;
        }
        let group = &self.groups[index];
        for choice in &options[index] {
            match choice {
                Some(id) => {
                    current.hold.insert(group.clone(), id.clone());
                }
                None => {
                    current.hold.remove(group);
                }
            }
            self.enumerate_rec(index + 1, options, current, out);
        }
        current.hold.remove(group);
    }

    fn feasible_target(&self, hold: &Schedule) -> bool {
        let ids = hold.held_ids();
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                if self.conflict(&ids[i], &ids[j]) {
                    return false;
                }
                if self.group_of_id(&ids[i]) == self.group_of_id(&ids[j]) {
                    return false;
                }
            }
        }
        for bundle in &self.topology.bundles {
            let chosen = bundle.to.iter().filter(|id| hold.holds(id)).count();
            if chosen > 1 {
                return false;
            }
            if chosen == 1 && bundle.from.iter().any(|id| hold.holds(id)) {
                return false;
            }
        }
        for group in &self.must_improve {
            match hold.get(group) {
                None if !self.allow_empty.contains(group) => return false,
                Some(id) if self.role_of(id) != Role::Grab => return false,
                _ => {}
            }
        }
        for group in &self.groups {
            if self.involved(group) {
                continue;
            }
            if self.start.get(group) != hold.get(group) {
                return false;
            }
        }
        true
    }

    fn involved(&self, group: &str) -> bool {
        for bundle in &self.topology.bundles {
            if bundle
                .from
                .iter()
                .chain(bundle.to.iter())
                .any(|id| self.group_of_id(id) == group)
            {
                return true;
            }
            if let Some(current) = self.start.get(group) {
                if bundle.to.iter().any(|id| self.conflict(id, current)) {
                    return true;
                }
            }
        }
        false
    }

    fn user_phi(&self, hold: &Schedule) -> Vec<i32> {
        self.groups
            .iter()
            .map(|group| match hold.get(group) {
                Some(id) => *self.rank.get(id).unwrap_or(&999),
                None if self.intentional_empty.contains(group) => 0,
                None if self.allow_empty.contains(group) => 50000,
                None => 100000,
            })
            .collect()
    }

    fn shortest_path(
        &self,
        start: &Schedule,
        goal: &Schedule,
    ) -> Option<(Vec<PlanStep>, PathCost)> {
        if start == goal {
            return Some((Vec::new(), PathCost::default()));
        }
        let mut dist: HashMap<String, PathCost> = HashMap::new();
        let mut prev: HashMap<String, (String, PlanStep)> = HashMap::new();
        let mut queue: Vec<(PathCost, Schedule)> = Vec::new();
        dist.insert(start.key(), PathCost::default());
        queue.push((PathCost::default(), start.clone()));
        let mut guard = 0;
        while let Some((cost, current)) = pop_best(&mut queue) {
            guard += 1;
            if guard > 200000 {
                break;
            }
            if dist.get(&current.key()).is_some_and(|known| cost > *known) {
                continue;
            }
            if current == *goal {
                return reconstruct(&prev, &start.key(), &goal.key()).map(|path| (path, cost));
            }
            for id in current.held_ids() {
                let group = self.group_of_id(&id);
                let next = current.without(&id, &group);
                let step = PlanStep {
                    op: StepOp::Delete,
                    teaching_class_id: id,
                    note: String::new(),
                    failover: Vec::new(),
                };
                let next_cost = add_cost(&cost, &next, &step, self);
                relax(
                    &mut dist, &mut prev, &mut queue, &current, next, step, next_cost,
                );
            }
            for id in goal.held_ids() {
                if current.holds(&id) || !self.can_add(&current, &id) {
                    continue;
                }
                let group = self.group_of_id(&id);
                let next = current.with(&id, &group);
                let step = PlanStep {
                    op: StepOp::Add,
                    teaching_class_id: id,
                    note: String::new(),
                    failover: Vec::new(),
                };
                let next_cost = add_cost(&cost, &next, &step, self);
                relax(
                    &mut dist, &mut prev, &mut queue, &current, next, step, next_cost,
                );
            }
        }
        None
    }

    fn path_authorized(&self, path: &[PlanStep], goal: &Schedule) -> bool {
        let mut hold = self.start.clone();
        let mut memo = HashMap::new();
        for step in path {
            match step.op {
                StepOp::Add => {
                    if !self.can_add(&hold, &step.teaching_class_id)
                        || !self.authorize(&hold, &step.teaching_class_id, goal, &mut memo, 0)
                    {
                        return false;
                    }
                    hold = hold.with(
                        &step.teaching_class_id,
                        &self.group_of_id(&step.teaching_class_id),
                    );
                }
                StepOp::Delete => {
                    let id = &step.teaching_class_id;
                    let group = self.group_of_id(id);
                    let was = hold.holds(id);
                    hold = hold.without(id, &group);
                    if !was || self.allow_empty.contains(&group) {
                        continue;
                    }
                    if !self.must_improve.contains(&group) && !self.restore.contains_key(&group) {
                        continue;
                    }
                    match goal.get(&group) {
                        None => return false,
                        Some(target) if self.role_of(target) == Role::Fallback => return false,
                        Some(target) if self.role_of(target) == Role::Grab => {
                            if !self.authorize(&hold, target, goal, &mut memo, 0) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                }
                StepOp::Check => {}
            }
        }
        hold == *goal
    }

    fn authorize(
        &self,
        hold: &Schedule,
        grab: &str,
        goal: &Schedule,
        memo: &mut HashMap<String, bool>,
        depth: i32,
    ) -> bool {
        if depth > 12 || grab.is_empty() {
            return false;
        }
        if hold.holds(grab) {
            return true;
        }
        let key = format!("{}|{grab}|{}", hold.key(), goal.key());
        if let Some(cached) = memo.get(&key) {
            return *cached;
        }
        if self.can_add(hold, grab) {
            memo.insert(key, true);
            return true;
        }
        let unlock = self.unlock_set(hold, grab);
        if unlock.is_empty() {
            memo.insert(key, false);
            return false;
        }
        let ok = if unlock.len() <= 4 {
            permutations(&unlock)
                .into_iter()
                .any(|order| self.authorize_order(hold, grab, goal, &order, memo, depth))
        } else {
            self.authorize_order(hold, grab, goal, &unlock, memo, depth)
        };
        memo.insert(key, ok);
        ok
    }

    fn authorize_order(
        &self,
        hold: &Schedule,
        grab: &str,
        goal: &Schedule,
        order: &[String],
        memo: &mut HashMap<String, bool>,
        depth: i32,
    ) -> bool {
        let mut next = hold.clone();
        for id in order {
            if !next.holds(id) {
                continue;
            }
            let group = self.group_of_id(id);
            next = next.without(id, &group);
            match goal.get(&group) {
                None if !self.allow_empty.contains(&group) && self.start.get(&group).is_some() => {
                    return false;
                }
                Some(need) if need == id => {}
                Some(need) if self.role_of(need) == Role::Grab => {
                    if !self.authorize(&next, need, goal, memo, depth + 1) {
                        return false;
                    }
                }
                Some(need) if self.role_of(need) == Role::Fallback => return false,
                _ => {}
            }
        }
        self.authorize(&next, grab, goal, memo, depth + 1)
    }

    fn can_add(&self, hold: &Schedule, id: &str) -> bool {
        if hold.holds(id) {
            return false;
        }
        let group = self.group_of_id(id);
        if hold.get(&group).is_some() {
            return false;
        }
        if hold.held_ids().iter().any(|held| self.conflict(held, id)) {
            return false;
        }
        self.unlock_set(hold, id).is_empty()
    }

    fn unlock_set(&self, hold: &Schedule, grab: &str) -> Vec<String> {
        let mut unlock = BTreeSet::new();
        let group = self.group_of_id(grab);
        for held in hold.held_ids() {
            if held != grab && (self.conflict(&held, grab) || self.group_of_id(&held) == group) {
                unlock.insert(held);
            }
        }
        for bundle in &self.topology.bundles {
            if bundle.to.iter().any(|id| id == grab) {
                for from in &bundle.from {
                    if hold.holds(from) {
                        unlock.insert(from.clone());
                    }
                }
            }
        }
        unlock.into_iter().collect()
    }

    fn linearize(&self, path: &[PlanStep], goal: &Schedule) -> Vec<PlanStep> {
        let mut steps = Vec::new();
        let mut gates = BTreeSet::new();
        for group in &self.must_improve {
            if let Some(id) = goal.get(group) {
                if self.role_of(id) == Role::Grab {
                    gates.insert(id.to_string());
                }
            }
        }
        for step in path {
            if step.op == StepOp::Add && self.role_of(&step.teaching_class_id) == Role::Grab {
                gates.insert(step.teaching_class_id.clone());
            }
        }
        for id in gates {
            steps.push(PlanStep {
                op: StepOp::Check,
                teaching_class_id: id.clone(),
                note: format!("退课门禁检查 {}", self.label_of(&id)),
                failover: Vec::new(),
            });
        }
        for step in path {
            let mut item = step.clone();
            item.note = match step.op {
                StepOp::Delete => format!("退掉 {}", self.label_of(&step.teaching_class_id)),
                StepOp::Add => format!("选入 {}", self.label_of(&step.teaching_class_id)),
                StepOp::Check => step.note.clone(),
            };
            if step.op == StepOp::Add {
                item.failover = self.failover_for(&step.teaching_class_id);
            }
            steps.push(item);
        }
        steps
    }

    fn failover_for(&self, primary: &str) -> Vec<PlanStep> {
        let group = self.group_of_id(primary);
        let mut nodes: Vec<_> = self
            .topology
            .nodes
            .iter()
            .filter(|node| group_of(node) == group && node.teaching_class_id != primary)
            .collect();
        nodes.sort_by(|left, right| {
            role_order(self.role_of(&left.teaching_class_id))
                .cmp(&role_order(self.role_of(&right.teaching_class_id)))
                .then(
                    self.rank
                        .get(&left.teaching_class_id)
                        .cmp(&self.rank.get(&right.teaching_class_id)),
                )
        });
        nodes
            .into_iter()
            .map(|node| PlanStep {
                op: StepOp::Add,
                teaching_class_id: node.teaching_class_id.clone(),
                note: format!(
                    "Failover {} {}",
                    self.role_of(&node.teaching_class_id).label(),
                    display(node)
                ),
                failover: Vec::new(),
            })
            .collect()
    }

    fn non_allowed_empties(&self, hold: &Schedule) -> i32 {
        self.groups
            .iter()
            .filter(|group| {
                hold.get(group).is_none()
                    && self.start.get(group).is_some()
                    && !self.allow_empty.contains(*group)
            })
            .count() as i32
    }

    fn unlock_size(&self, hold: &Schedule) -> i32 {
        hold.held_ids()
            .into_iter()
            .filter(|id| !self.start.holds(id))
            .map(|id| self.unlock_set(&self.start, &id).len() as i32)
            .sum()
    }

    fn protected_empties(&self, hold: &Schedule) -> i32 {
        self.groups
            .iter()
            .filter(|group| {
                (self.must_improve.contains(*group) || self.restore.contains_key(*group))
                    && !self.allow_empty.contains(*group)
                    && hold.get(group).is_none()
                    && self.start.get(group).is_some()
            })
            .count() as i32
    }

    fn conflict(&self, left: &str, right: &str) -> bool {
        self.topology
            .conflicts
            .iter()
            .any(|(a, b)| (a == left && b == right) || (a == right && b == left))
    }

    fn role_of(&self, id: &str) -> Role {
        *self.role.get(id).unwrap_or(&Role::Fallback)
    }

    fn group_of_id(&self, id: &str) -> String {
        self.by_id
            .get(id)
            .map(|node| group_of(node))
            .unwrap_or_else(|| id.to_string())
    }

    fn label_of(&self, id: &str) -> String {
        self.by_id
            .get(id)
            .map(|node| display(node))
            .unwrap_or_else(|| id.to_string())
    }
}

fn add_cost(prev: &PathCost, next: &Schedule, step: &PlanStep, solver: &Solver<'_>) -> PathCost {
    let empty = solver.protected_empties(next);
    PathCost {
        max_empty: prev.max_empty.max(empty),
        empty_time: prev.empty_time + empty,
        risky_deletes: prev.risky_deletes + i32::from(step.op == StepOp::Delete),
        length: prev.length + 1,
    }
}

fn relax(
    dist: &mut HashMap<String, PathCost>,
    prev: &mut HashMap<String, (String, PlanStep)>,
    queue: &mut Vec<(PathCost, Schedule)>,
    current: &Schedule,
    next: Schedule,
    step: PlanStep,
    cost: PathCost,
) {
    let key = next.key();
    if dist.get(&key).is_some_and(|old| *old <= cost) {
        return;
    }
    dist.insert(key.clone(), cost.clone());
    prev.insert(key, (current.key(), step));
    queue.push((cost, next));
}

fn pop_best(queue: &mut Vec<(PathCost, Schedule)>) -> Option<(PathCost, Schedule)> {
    if queue.is_empty() {
        return None;
    }
    let mut best = 0;
    for index in 1..queue.len() {
        if queue[index].0 < queue[best].0 {
            best = index;
        }
    }
    Some(queue.swap_remove(best))
}

fn reconstruct(
    prev: &HashMap<String, (String, PlanStep)>,
    start: &str,
    goal: &str,
) -> Option<Vec<PlanStep>> {
    let mut steps = Vec::new();
    let mut current = goal.to_string();
    while current != start {
        let (from, step) = prev.get(&current)?;
        steps.push(step.clone());
        current = from.clone();
    }
    steps.reverse();
    Some(steps)
}

fn permutations(items: &[String]) -> Vec<Vec<String>> {
    let mut items = items.to_vec();
    let mut out = Vec::new();
    permute(&mut items, 0, &mut out);
    out
}

fn permute(items: &mut [String], index: usize, out: &mut Vec<Vec<String>>) {
    if index >= items.len() {
        out.push(items.to_vec());
        return;
    }
    for swap in index..items.len() {
        items.swap(index, swap);
        permute(items, index + 1, out);
        items.swap(index, swap);
    }
}

fn normalize(topology: &mut Topology) {
    if topology.name.trim().is_empty() {
        topology.name = "未命名任务".to_string();
    }
    for node in &mut topology.nodes {
        node.teaching_class_id = node.teaching_class_id.trim().to_string();
        if node.course_number.trim().is_empty() && !node.group.trim().is_empty() {
            node.course_number = node.group.trim().to_string();
        }
        if node.group.trim().is_empty() {
            node.group = if node.course_number.trim().is_empty() {
                node.teaching_class_id.clone()
            } else {
                node.course_number.trim().to_string()
            };
        }
        if node.label.trim().is_empty() {
            node.label = node.teaching_class_id.clone();
        }
    }
    topology
        .nodes
        .retain(|node| !node.teaching_class_id.is_empty());
    auto_time_conflicts(topology);
    if !topology.replace_edges.is_empty() {
        for (from, to) in topology.replace_edges.clone() {
            if let Some(node) = topology
                .nodes
                .iter_mut()
                .find(|node| node.teaching_class_id == from)
            {
                node.selected = true;
                node.target = false;
            }
            if let Some(node) = topology
                .nodes
                .iter_mut()
                .find(|node| node.teaching_class_id == to)
            {
                node.selected = false;
                node.target = true;
            }
        }
        topology.bundles = bundles_from_edges(&topology.replace_edges);
    }
    if topology.bundles.is_empty() {
        let from: Vec<String> = topology
            .nodes
            .iter()
            .filter(|node| node.selected && !node.target)
            .map(|node| node.teaching_class_id.clone())
            .collect();
        let to: Vec<String> = topology
            .nodes
            .iter()
            .filter(|node| node.target && !node.selected)
            .map(|node| node.teaching_class_id.clone())
            .collect();
        if !from.is_empty() || !to.is_empty() {
            topology.bundles.push(Bundle {
                id: "auto".to_string(),
                from,
                to,
            });
        }
    }
}

fn bundles_from_edges(edges: &[(String, String)]) -> Vec<Bundle> {
    let mut parent: HashMap<String, String> = HashMap::new();
    for (from, to) in edges {
        if from.is_empty() || to.is_empty() || from == to {
            continue;
        }
        parent.entry(from.clone()).or_insert_with(|| from.clone());
        parent.entry(to.clone()).or_insert_with(|| to.clone());
        union_parent(&mut parent, from, to);
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let ids: Vec<String> = parent.keys().cloned().collect();
    for id in ids {
        let root = find_parent(&mut parent, &id);
        groups.entry(root).or_default().push(id);
    }
    let mut bundles = Vec::new();
    for (index, members) in groups.into_values().enumerate() {
        let set: HashSet<String> = members.into_iter().collect();
        let mut from: Vec<String> = edges
            .iter()
            .filter(|(src, _)| set.contains(src))
            .map(|(src, _)| src.clone())
            .collect();
        let mut to: Vec<String> = edges
            .iter()
            .filter(|(_, dst)| set.contains(dst))
            .map(|(_, dst)| dst.clone())
            .collect();
        from.sort();
        from.dedup();
        to.sort();
        to.dedup();
        if from.is_empty() || to.is_empty() {
            continue;
        }
        bundles.push(Bundle {
            id: format!("b{}", index + 1),
            from,
            to,
        });
    }
    bundles
}

fn find_parent(parent: &mut HashMap<String, String>, id: &str) -> String {
    let current = parent.get(id).cloned().unwrap_or_else(|| id.to_string());
    if current != id {
        let root = find_parent(parent, &current);
        parent.insert(id.to_string(), root.clone());
        root
    } else {
        current
    }
}

fn union_parent(parent: &mut HashMap<String, String>, left: &str, right: &str) {
    let a = find_parent(parent, left);
    let b = find_parent(parent, right);
    if a != b {
        parent.insert(b, a);
    }
}

fn auto_time_conflicts(topology: &mut Topology) {
    let nodes = topology.nodes.clone();
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            if !time_overlap(&nodes[i], &nodes[j]) {
                continue;
            }
            if group_of(&nodes[i]) == group_of(&nodes[j]) {
                continue;
            }
            let left = nodes[i].teaching_class_id.clone();
            let right = nodes[j].teaching_class_id.clone();
            let exists = topology
                .conflicts
                .iter()
                .any(|(a, b)| (a == &left && b == &right) || (a == &right && b == &left));
            if !exists {
                topology.conflicts.push((left, right));
            }
        }
    }
}

fn time_overlap(left: &CourseNode, right: &CourseNode) -> bool {
    for (day, begin, end) in left.meetings() {
        for (other_day, other_begin, other_end) in right.meetings() {
            if day != 0
                && day == other_day
                && begin != 0
                && other_begin != 0
                && begin <= other_end.max(other_begin)
                && other_begin <= end.max(begin)
            {
                return true;
            }
        }
    }
    false
}

pub fn parse_meetings(place: &str) -> Vec<(u32, u32, u32)> {
    let chars: Vec<char> = place.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some((day, next)) = weekday_at(&chars, i) {
            if let Some((begin, end, after)) = section_after(&chars, next) {
                let item = (day, begin, end.max(begin));
                if !out.contains(&item) {
                    out.push(item);
                }
                i = after;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn weekday_at(chars: &[char], index: usize) -> Option<(u32, usize)> {
    if chars.get(index) == Some(&'星') && chars.get(index + 1) == Some(&'期') {
        return weekday_num(*chars.get(index + 2)?).map(|day| (day, index + 3));
    }
    if chars.get(index) == Some(&'周') {
        return weekday_num(*chars.get(index + 1)?).map(|day| (day, index + 2));
    }
    None
}

fn weekday_num(ch: char) -> Option<u32> {
    Some(match ch {
        '一' => 1,
        '二' => 2,
        '三' => 3,
        '四' => 4,
        '五' => 5,
        '六' => 6,
        '日' | '天' => 7,
        _ => return None,
    })
}

fn section_after(chars: &[char], mut index: usize) -> Option<(u32, u32, usize)> {
    while index < chars.len() && (chars[index].is_whitespace() || chars[index] == '第') {
        index += 1;
    }
    let (begin, mut next) = take_u32(chars, index)?;
    index = next;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    let end = if chars.get(index) == Some(&'-') || chars.get(index) == Some(&'－') {
        index += 1;
        while index < chars.len() && (chars[index].is_whitespace() || chars[index] == '第') {
            index += 1;
        }
        let (end, after) = take_u32(chars, index)?;
        next = after;
        end
    } else {
        begin
    };
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    if chars.get(next) == Some(&'节') {
        next += 1;
    }
    Some((begin, end, next))
}

fn take_u32(chars: &[char], index: usize) -> Option<(u32, usize)> {
    let mut next = index;
    while next < chars.len() && chars[next].is_ascii_digit() {
        next += 1;
    }
    if next == index {
        return None;
    }
    let value: String = chars[index..next].iter().collect();
    Some((value.parse().ok()?, next))
}

fn group_of(node: &CourseNode) -> String {
    if !node.group.trim().is_empty() {
        node.group.trim().to_string()
    } else if !node.course_number.trim().is_empty() {
        node.course_number.trim().to_string()
    } else {
        node.teaching_class_id.clone()
    }
}

fn display(node: &CourseNode) -> String {
    if node.label.trim().is_empty() {
        node.teaching_class_id.clone()
    } else {
        format!("{} ({})", node.label, node.teaching_class_id)
    }
}

fn role_order(role: Role) -> i32 {
    match role {
        Role::Grab => 0,
        Role::Fallback => 1,
        Role::Restore => 2,
    }
}
