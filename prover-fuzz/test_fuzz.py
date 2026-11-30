import unittest

import fuzz


class ExpressionTests(unittest.TestCase):
    def test_overflow_is_reported(self):
        product = ("*", ("x",), ("y",))
        self.assertEqual(fuzz.evaluate(product, 4294967296, 4294967296), None)
        self.assertEqual(fuzz.evaluate(product, 4294967295, 4294967297), 18446744073709551615)

    def test_largest_safe_x_is_tight(self):
        product = ("*", ("x",), ("y",))
        top = fuzz.largest_safe_x(product, 4294967295)
        self.assertEqual(top, 4294967297)
        self.assertIsNotNone(fuzz.evaluate(product, top, 4294967295))
        self.assertIsNone(fuzz.evaluate(product, top + 1, 4294967295))

    def test_render_parenthesizes(self):
        expr = ("+", ("*", ("x",), ("c", 3)), ("<<", ("y",), 2))
        self.assertEqual(fuzz.render(expr), "((x * 3) + (y <<< 2))")


class GeneratorTests(unittest.TestCase):
    def test_same_seed_same_program(self):
        self.assertEqual(fuzz.generate(7), fuzz.generate(7))

    def test_every_program_has_a_main_and_a_label(self):
        for seed in range(500):
            made = fuzz.generate(seed)
            if made is None:
                continue
            name, program = made
            self.assertIn("def main", program)
            self.assertTrue(name.endswith(("-sound", "-edge", "sound", "edge")))

    def test_all_families_are_reachable(self):
        seen = set()
        for seed in range(2000):
            made = fuzz.generate(seed)
            if made:
                seen.add(made[0].split("-")[0])
        self.assertEqual(seen, {"nat", "index", "loop", "mask", "modulo", "tonat", "growth", "truncation", "shift"})


if __name__ == "__main__":
    unittest.main()
