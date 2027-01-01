"""Regressions for the public API list renderer (no compiler or network)."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('api_lists', Path(__file__).with_name('api-lists.py'))
api = importlib.util.module_from_spec(spec)
spec.loader.exec_module(api)


def store(crate, index, paths, root):
    return api.Store(crate, {
        'root': root,
        'index': {str(key): value for key, value in index.items()},
        'paths': {str(key): value for key, value in paths.items()},
    })


def item(item_id, name, kind, inner, visibility='public'):
    return {'id': item_id, 'name': name, 'visibility': visibility,
            'attrs': [], 'inner': {kind: inner}}


class ApiLists(unittest.TestCase):
    def synthetic_stores(self):
        core_index = {
            1: item(1, 'scarlet_ui_core', 'module', {'items': [2, 3, 4, 5, 6]}),
            2: item(2, 'event', 'module', {'items': [10]}),
            3: item(3, 'Event', 'use', {'source': 'event::Event', 'name': 'Event', 'id': 10, 'is_glob': False}),
            4: item(4, 'backend', 'module', {'items': [11]}),
            5: item(5, 'Color', 'struct', {'kind': {'plain': {'fields': [13, 14], 'has_stripped_fields': True}}}),
            6: item(6, 'prelude', 'module', {'items': [15]}),
            7: item(7, None, 'impl', {'trait': None, 'for': {'resolved_path': {'id': 5}},
                                      'items': [17, 18]}),
            10: item(10, 'Event', 'enum', {
                'has_stripped_variants': False,
                'variants': [20, 21],
            }),
            11: item(11, 'PaintBackend', 'trait', {'items': []}),
            13: item(13, 'red', 'struct_field', {'kind': 'plain'}, 'public'),
            14: item(14, 'hidden', 'struct_field', {'kind': 'plain'}, 'default'),
            15: item(15, 'Event', 'use', {'source': 'crate::event::Event', 'name': 'Event', 'id': 10, 'is_glob': False}),
            17: item(17, 'new', 'function', {}, 'public'),
            18: item(18, 'hidden', 'function', {}, 'default'),
            20: item(20, 'Click', 'variant', {'kind': {'struct': {'fields': [22], 'has_stripped_fields': False}}}),
            21: item(21, 'Close', 'variant', {'kind': {'unit': None}}),
            22: item(22, 'x', 'struct_field', {'kind': 'plain'}, 'default'),
        }
        core_paths = {
            1: {'crate_id': 0, 'path': ['scarlet_ui_core'], 'kind': 'module'},
            2: {'crate_id': 0, 'path': ['scarlet_ui_core', 'event'], 'kind': 'module'},
            4: {'crate_id': 0, 'path': ['scarlet_ui_core', 'backend'], 'kind': 'module'},
            5: {'crate_id': 0, 'path': ['scarlet_ui_core', 'Color'], 'kind': 'struct'},
            6: {'crate_id': 0, 'path': ['scarlet_ui_core', 'prelude'], 'kind': 'module'},
            10: {'crate_id': 0, 'path': ['scarlet_ui_core', 'event', 'Event'], 'kind': 'enum'},
            11: {'crate_id': 0, 'path': ['scarlet_ui_core', 'backend', 'PaintBackend'], 'kind': 'trait'},
        }
        facade_index = {
            1: item(1, 'scarlet_ui', 'module', {'items': [2, 3]}),
            2: item(2, None, 'use', {'source': 'scarlet_ui_core', 'name': 'scarlet_ui_core', 'id': 9, 'is_glob': True}),
            3: item(3, 'ApplicationRunExt', 'trait', {'items': [4]}),
            4: item(4, 'run', 'function', {'has_body': True}, 'default'),
        }
        facade_paths = {
            1: {'crate_id': 0, 'path': ['scarlet_ui'], 'kind': 'module'},
            9: {'crate_id': 1, 'path': ['scarlet_ui_core'], 'kind': 'module'},
        }
        return {
            'scarlet_ui_core': store('scarlet_ui_core', core_index, core_paths, 1),
            'scarlet_ui': store('scarlet_ui', facade_index, facade_paths, 1),
        }

    def test_renders_layers_and_excludes_backend(self):
        text = api.render(self.synthetic_stores())
        lines = text.splitlines()
        self.assertIn('mod scarlet_ui', lines)
        self.assertIn('mod scarlet_ui::event', lines)
        self.assertIn('enum scarlet_ui::Event', lines)
        self.assertIn('reexport scarlet_ui::event::Event = scarlet_ui::Event', lines)
        self.assertIn('reexport scarlet_ui::prelude::Event = scarlet_ui::Event', lines)
        self.assertIn('variant scarlet_ui::Event::Click', lines)
        self.assertIn('field scarlet_ui::Event::Click.x', lines)
        self.assertIn('struct scarlet_ui::Color', lines)
        self.assertIn('field scarlet_ui::Color.red', lines)
        self.assertIn('method scarlet_ui::Color::new', lines)
        self.assertIn('trait scarlet_ui::ApplicationRunExt', lines)
        self.assertIn('method scarlet_ui::ApplicationRunExt::run', lines)
        self.assertNotIn('field scarlet_ui::Color.hidden', lines)
        self.assertNotIn('method scarlet_ui::Color::hidden', lines)
        self.assertFalse(any('backend' in line for line in lines))

    def test_follows_a_reexported_derive_with_another_id_in_the_index(self):
        macros = store('scarlet_ui_macros', {
            1: item(1, 'View', 'proc_macro', {'kind': 'derive', 'helpers': []}),
            2: item(2, 'scarlet_ui_macros', 'module', {'items': [1]}),
        }, {
            2: {'crate_id': 0, 'path': ['scarlet_ui_macros'], 'kind': 'module'},
            5: {'crate_id': 0, 'path': ['scarlet_ui_macros', 'View'], 'kind': 'proc_derive'},
        }, 2)
        facade = store('scarlet_ui', {
            1: item(1, 'scarlet_ui', 'module', {'items': [2]}),
            2: item(2, None, 'use', {'source': 'scarlet_ui_macros::View', 'name': 'View', 'id': 3, 'is_glob': False}),
        }, {
            3: {'crate_id': 1, 'path': ['scarlet_ui_macros', 'View'], 'kind': 'proc_derive'},
        }, 1)
        lines = api.render({'scarlet_ui': facade, 'scarlet_ui_macros': macros}).splitlines()
        self.assertIn('proc-macro scarlet_ui::View', lines)
        self.assertIn('reexport scarlet_ui_macros::View = scarlet_ui::View', lines)

    def test_compare_reports_disappeared_and_new_items(self):
        expected = '# header\nfn scarlet_ui::kept\nstruct scarlet_ui::gone\n'
        actual = '# header\nfn scarlet_ui::kept\nfn scarlet_ui::added\n'
        messages = '\n'.join(api.compare(expected, actual))
        self.assertIn('  - struct scarlet_ui::gone', messages)
        self.assertIn('  + fn scarlet_ui::added', messages)
        self.assertNotIn('moved', messages)

    def test_compare_reports_a_move_without_repeating_members(self):
        expected = (
            '# header\n'
            'struct scarlet_ui::Old\n'
            'method scarlet_ui::Old::new\n'
            'field scarlet_ui::Old.value\n'
            'reexport scarlet_ui::old::Old = scarlet_ui::Old\n'
        )
        actual = (
            '# header\n'
            'struct scarlet_ui::module::Old\n'
            'method scarlet_ui::module::Old::new\n'
            'field scarlet_ui::module::Old.value\n'
            'reexport scarlet_ui::old::Old = scarlet_ui::module::Old\n'
        )
        messages = api.compare(expected, actual)
        self.assertEqual(messages, [
            'Public items that moved:',
            '  ~ struct scarlet_ui::Old -> struct scarlet_ui::module::Old',
        ])

    def test_trait_members_keep_defaults_apart(self):
        self.assertEqual(api.trait_member_label('function', {'has_body': False}), 'required-method')
        self.assertEqual(api.trait_member_label('function', {'has_body': True}), 'method')
        self.assertEqual(
            api.trait_member_label('assoc_type', {'type': None}), 'required-assoc-type')
        self.assertEqual(
            api.trait_member_label('assoc_type', {'type': {'primitive': 'u32'}}), 'assoc-type')
        self.assertEqual(
            api.trait_member_label('assoc_const', {'value': None}), 'required-assoc-const')
        self.assertEqual(
            api.trait_member_label('assoc_const', {'value': '1'}), 'assoc-const')

    def test_rustdoc_format_version_is_checked(self):
        api.check_format('scarlet_ui', {'format_version': 57})
        with self.assertRaises(SystemExit) as error:
            api.check_format('scarlet_ui', {'format_version': 56})
        self.assertIn('nightly-2025-12-31', str(error.exception))

    def test_committed_list_is_sorted_and_unique(self):
        lines = api.OUTPUT.read_text().splitlines()
        body = [line for line in lines if not line.startswith('#')]
        self.assertEqual(body, sorted(set(body)))
        self.assertIn('mod scarlet_ui::prelude', body)


if __name__ == '__main__':
    unittest.main()
