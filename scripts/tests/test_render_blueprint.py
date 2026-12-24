import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
RENDER = ROOT / "scripts/render_blueprint.py"
EXAMPLES = ROOT / "blueprints/examples"
NS = {"svg": "http://www.w3.org/2000/svg"}


class RenderTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        self.doc = json.loads((EXAMPLES / "reference-v2.json").read_text())

    def cli(self, blueprint, name="output", layout=None):
        output = self.work / name
        args = [sys.executable, str(RENDER), str(blueprint), "--output-dir", str(output)]
        if layout is not None:
            args.extend(["--layout", str(layout)])
        result = subprocess.run(args, cwd=self.work, capture_output=True, text=True)
        return result, output

    def save(self, doc, name="fixture.json"):
        path = self.work / name
        path.write_text(json.dumps(doc), encoding="utf-8")
        return path

    def successful(self, doc, name="output", layout=None):
        result, output = self.cli(doc, name, layout)
        self.assertEqual(result.returncode, 0, result.stderr)
        return output

    def check_invalid(self, doc, diagnostic, layout=None):
        result, output = self.cli(doc, layout=layout)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(diagnostic, result.stderr)
        self.assertFalse(output.exists())

    def test_both_examples_have_svg_and_accessible_html(self):
        for revision in (1, 2):
            with self.subTest(revision=revision):
                output = self.successful(EXAMPLES / f"reference-v{revision}.json", f"rev{revision}")
                svg = ET.parse(output / "blueprint.svg").getroot()
                self.assertEqual(svg.attrib["role"], "img")
                self.assertIn(f"revision {revision}", svg.find("svg:title", NS).text)
                self.assertIn("not physical wiring", svg.find("svg:desc", NS).text)
                html = (output / "blueprint.html").read_text()
                for text in ("<!doctype html>", "lang=\"en\"", "caption>Observation capabilities",
                             'scope="col"', "Evidence sources", "Logical relationships",
                             "ambient_air_temperature", "not physical wiring"):
                    self.assertIn(text, html)

    def test_deterministic_and_array_order_independent(self):
        out1 = self.successful(self.save(self.doc, "first.json"), "first")
        reverse = copy.deepcopy(self.doc)
        for key in ("components", "networks", "relationships", "capabilities", "evidence"):
            reverse[key].reverse()
        out2 = self.successful(self.save(reverse, "second.json"), "second")
        for name in ("blueprint.svg", "blueprint.html"):
            self.assertEqual((out1 / name).read_bytes(), (out2 / name).read_bytes())

    def test_layout_hints_reorder_only_existing_nodes(self):
        source = self.save(self.doc)
        hints = self.save({"component_order": ["maintenance_source"]}, "layout.json")
        out = self.successful(source, layout=hints)
        tree = ET.parse(out / "blueprint.svg").getroot()
        ids = [node.attrib["id"] for node in tree.findall("svg:g", NS) if node.attrib.get("id", "").startswith("component-")]
        self.assertEqual(ids, ["component-maintenance_source", "component-collector", "component-environment_source"])
        self.assertEqual(len([node for node in tree.findall("svg:g", NS)
                              if node.attrib.get("id", "").startswith("relationship-")]), len(self.doc["relationships"]))

    def test_invalid_layout_cannot_invent_references(self):
        source = self.save(self.doc)
        for layout in ({"component_order": ["unknown"]},
                       {"network_order": ["logical_network", "logical_network"]}):
            with self.subTest(layout=layout):
                self.check_invalid(source, "unique existing IDs", self.save(layout, "layout.json"))

    def test_layout_cannot_change_semantics(self):
        self.check_invalid(self.save(self.doc), "layout fields", self.save({"status": "observed"}, "layout.json"))

    def test_validation_fails_before_writing(self):
        self.doc["relationships"][0]["network_id"] = "not_defined"
        self.check_invalid(self.save(self.doc), "dangling reference")

    def test_existing_output_is_not_overwritten(self):
        path = self.save(self.doc)
        output = self.successful(path)
        original = (output / "blueprint.svg").read_bytes()
        result, _ = self.cli(path)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((output / "blueprint.svg").read_bytes(), original)

    def test_render_only_listed_edges_with_unknown_style(self):
        self.doc["relationships"] = [self.doc["relationships"][0]]
        self.doc["relationships"][0].update(status="unknown", evidence_id=None)
        output = self.successful(self.save(self.doc))
        svg = ET.parse(output / "blueprint.svg").getroot()
        edges = [g for g in svg.findall("svg:g", NS) if g.attrib.get("id", "").startswith("relationship-")]
        self.assertEqual(len(edges), 1)
        self.assertEqual(edges[0].find("svg:line", NS).attrib["stroke-dasharray"], "2 5")
        self.assertIn("unknown", edges[0].find("svg:title", NS).text)
        self.assertNotIn("relationship-collector_link", (output / "blueprint.svg").read_text())

    def test_availability_independent_of_evidence(self):
        self.doc["capabilities"][0]["availability"] = "unsupported"
        output = self.successful(self.save(self.doc))
        html = (output / "blueprint.html").read_text()
        self.assertIn("ambient_air_temperature: unsupported; evidence state declared", html)
        self.assertIn("distance_to_service: unknown; evidence state unknown", html)

    def test_escaping_and_wrapping_long_labels(self):
        label = "<script>alert(&quot;example&quot;)</script> " + "long" * 40
        self.doc["components"][0]["label"] = label
        output = self.successful(self.save(self.doc))
        svg = ET.parse(output / "blueprint.svg").getroot()
        group = next(node for node in svg.findall("svg:g", NS) if node.attrib.get("id") == "component-environment_source")
        self.assertEqual(group.find("svg:title", NS).text, label)
        labels = group.findall("svg:text", NS)
        self.assertGreater(len(labels), 4)
        self.assertTrue(all(len(item.text) <= 36 for item in labels))
        box = group.find("svg:rect", NS)
        self.assertLess(int(labels[-1].attrib["y"]), int(box.attrib["y"]) + int(box.attrib["height"]))
        html = (output / "blueprint.html").read_text()
        self.assertNotIn("<script>", html)
        self.assertIn("&lt;script&gt;", html)

    def test_illegal_xml_text_fails_before_writing(self):
        self.doc["components"][0]["label"] = "text\x00"
        self.check_invalid(self.save(self.doc), "cannot be represented in XML")

    def test_empty_inventory_does_not_invent_edges(self):
        for key in ("relationships", "capabilities", "components", "networks"):
            self.doc[key] = []
        output = self.successful(self.save(self.doc))
        self.assertNotIn("relationship-", (output / "blueprint.svg").read_text())
        self.assertIn("No logical relationships declared", (output / "blueprint.svg").read_text())

if __name__ == "__main__":
    unittest.main()
