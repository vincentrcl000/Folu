import sys, pathlib
sys.path.insert(0, "/Users/vincent/.he/workspace-7poem/skills/7poem/scripts")
import stage_gate, ddd_tree, ddd_run

root = pathlib.Path("/Users/vincent/Myprojects/Folu")
tree = ddd_tree.load(root)
nodes = sys.argv[1:] or ["n-0009"]
total_bad = 0
for nid in nodes:
    node = ddd_tree.find(tree["root"], nid)
    stage_id, action, gate = ddd_run.stage_of(tree, node)
    print(f"=== {nid} <{node['title'][:44]}> kind={node['kind']} status={node['status']} stage={stage_id}")
    if not stage_id:
        print("   (no dispatchable stage)")
        continue
    bad = 0
    for c in stage_gate.verify_stage(root, tree, node, stage_id, None):
        if not c.ok:
            bad += 1
        print(f"  [{'PASS' if c.ok else 'FAIL'}] {c.id}: {c.detail}")
    total_bad += bad
print(f"\nTOTAL FAIL = {total_bad}")