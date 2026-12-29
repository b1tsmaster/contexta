; Python definitions
(function_definition name: (identifier) @name) @definition.function
(class_definition name: (identifier) @name) @definition.class

; Inheritance
(class_definition superclasses: (argument_list (identifier) @reference.extends))
(class_definition superclasses: (argument_list (attribute attribute: (identifier) @reference.extends)))

; Calls
(call function: (identifier) @name) @reference.call
(call function: (attribute attribute: (identifier) @name)) @reference.call

; Imports
(import_statement name: (dotted_name) @import.path) @reference.import
(import_statement name: (aliased_import name: (dotted_name) @import.path)) @reference.import
(import_from_statement module_name: (dotted_name) @import.path) @reference.import
(import_from_statement module_name: (relative_import) @import.path) @reference.import
